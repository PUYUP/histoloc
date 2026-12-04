package store

import (
	"context"
	"encoding/hex"
	"time"

	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/repourl"
)

// What is behind one bar of the activity and churn charts. Every list selects what its chart
// counts, so the totals are the numbers on the bars.

type ActivityCommit struct {
	Series    string    `json:"series"`
	SHA       string    `json:"sha"`
	Title     string    `json:"title"` // "" until the scanner has read it
	At        time.Time `json:"at"`
	Author    string    `json:"author"`
	CoAuthors []string  `json:"co_authors,omitempty"`
	URL       string    `json:"url,omitempty"`
	Added     int64     `json:"added"` // lines of the chosen kinds
	Removed   int64     `json:"removed"`
}

type ActivityCommits struct {
	Total   int64            `json:"total"`
	Commits []ActivityCommit `json:"commits"`
}

type ActivityPerson struct {
	Name    string `json:"name"`
	Login   string `json:"login,omitempty"` // GitHub account, when GitHub links their commits to one
	AI      bool   `json:"ai,omitempty"`
	Bot     bool   `json:"bot,omitempty"`
	Commits int64  `json:"commits"`
}

type ActivityPeople struct {
	Total  int64            `json:"total"`
	People []ActivityPerson `json:"people"`
}

// PeriodEnd is the end of the calendar period that starts at t, as Activity cuts them
// (weeks from Sunday); false when no such period starts then.
func PeriodEnd(bucket string, t time.Time) (time.Time, bool) {
	switch bucket {
	case "day":
		return t.AddDate(0, 0, 1), true
	case "week":
		return t.AddDate(0, 0, 7), t.Weekday() == time.Sunday
	case "month":
		return t.AddDate(0, 1, 0), t.Day() == 1
	case "quarter":
		return t.AddDate(0, 3, 0), t.Day() == 1 && t.Month()%3 == 1
	case "year":
		return t.AddDate(1, 0, 0), t.YearDay() == 1
	}
	return t, false
}

// ActivityCommits lists the commits of [from, to), newest first.
func (s *Store) ActivityCommits(ctx context.Context, project int64, f PeopleFilter, from, to time.Time, offset, limit int) (*ActivityCommits, error) {
	var err error
	if f.src, err = s.sourceIDs(ctx, project); err != nil {
		return nil, err
	}
	f.from, f.to = &from, &to
	out := &ActivityCommits{Commits: []ActivityCommit{}}
	rows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+partCTE(f)+`,
ids AS (SELECT DISTINCT id, committed_at FROM pf),
page AS (SELECT id, committed_at FROM ids ORDER BY committed_at DESC, id DESC LIMIT $5 OFFSET $6)
SELECT (SELECT count(*) FROM ids), so.series, p.new_sha, COALESCE(p.title, ''), page.committed_at, p.author_name, r.url,
       `+coAuthors+`, l.a, l.r
  FROM page JOIN churn_pairs p ON p.id = page.id JOIN sources so ON so.id = p.source_id JOIN repos r ON r.id = so.repo_id
 CROSS JOIN LATERAL (`+linesOf(f.Myers, "p.id", "p.source_id", "p.new_sha", "$7")+`) l
 ORDER BY page.committed_at DESC, page.id DESC`, project, nil, f.Series, f.Bots, limit, offset, f.Kinds)
	if err != nil {
		return nil, err
	}
	out.Commits, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (ActivityCommit, error) {
		return scanCommit(r, &out.Total)
	})
	return out, err
}

// linesOf is the query for the lines one commit added (a) and removed (r) in the given kinds of files.
func linesOf(myers bool, pair, source, sha, kinds string) string {
	if myers {
		return `SELECT COALESCE(sum(cs.added), 0)::bigint a, COALESCE(sum(cs.removed), 0)::bigint r
  FROM commit_files cs WHERE cs.source_id = ` + source + ` AND cs.sha = ` + sha + ` AND ` + kindCase + ` = ANY(` + kinds + `)`
	}
	return `SELECT COALESCE(sum(cs.lines_added), 0)::bigint a, COALESCE(sum(cs.lines_removed), 0)::bigint r
  FROM churn_stats cs WHERE cs.pair_id = ` + pair + ` AND ` + kindCase + ` = ANY(` + kinds + `)`
}

const coAuthors = `ARRAY(SELECT DISTINCT ON (x.k) x.n FROM unnest(p.coauthor_keys, p.coauthor_names) x(k, n) WHERE x.k <> p.author_key ORDER BY x.k)`

func scanCommit(r pgx.CollectableRow, total *int64) (ActivityCommit, error) {
	var c ActivityCommit
	var sha []byte
	var repo string
	err := r.Scan(total, &c.Series, &sha, &c.Title, &c.At, &c.Author, &repo, &c.CoAuthors, &c.Added, &c.Removed)
	c.Title, c.Author = public(c.Title), public(c.Author)
	for i := range c.CoAuthors {
		c.CoAuthors[i] = public(c.CoAuthors[i])
	}
	c.SHA = hex.EncodeToString(sha)
	c.URL = repourl.CommitURL(repo, c.SHA)
	return c, err
}

// ChurnCommits lists the commits behind one bar of Churn (perCommit as there) or, with myers, of
// ChurnMyers: the same selection, so nobody is left out and merges count as the chart says.
func (s *Store) ChurnCommits(ctx context.Context, project int64, series string, kinds []string, perCommit, myers bool, from, to time.Time, offset, limit int) (*ActivityCommits, error) {
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}
	which := "p.kind = 'commit'"
	if perCommit {
		which = authored
	}
	ids := `SELECT p.id, p.source_id, p.new_sha sha, p.committed_at at, p.committed_at
  FROM churn_pairs p WHERE p.source_id IN (` + src + `) AND ` + which + ` AND p.status = 'done' AND p.committed_at >= $1 AND p.committed_at < $2`
	if myers {
		ids = `SELECT p.id, cl.source_id, cl.sha, cl.day::timestamp AT TIME ZONE 'UTC' at, p.committed_at
  FROM commit_lines cl LEFT JOIN LATERAL (
       SELECT id, committed_at FROM churn_pairs p WHERE p.source_id = cl.source_id AND p.new_sha = cl.sha AND p.kind IN ('commit', 'side') LIMIT 1) p ON true
 WHERE cl.source_id IN (` + src + `) AND cl.day >= ($1::timestamptz AT TIME ZONE 'UTC')::date AND cl.day < ($2::timestamptz AT TIME ZONE 'UTC')::date`
	}
	out := &ActivityCommits{Commits: []ActivityCommit{}}
	rows, err := s.DB.Query(ctx, `WITH ids AS (SELECT i.*, so.series, so.repo_id FROM (`+ids+`) i JOIN sources so ON so.id = i.source_id WHERE $3 = '' OR so.series = $3),
page AS (SELECT * FROM ids ORDER BY at DESC, committed_at DESC, sha LIMIT $5 OFFSET $6)
SELECT (SELECT count(*) FROM ids), page.series, page.sha, COALESCE(p.title, ''), page.at, COALESCE(p.author_name, ''), r.url,
       `+coAuthors+`, l.a, l.r
  FROM page JOIN repos r ON r.id = page.repo_id LEFT JOIN churn_pairs p ON p.id = page.id CROSS JOIN LATERAL (`+linesOf(myers, "page.id", "page.source_id", "page.sha", "$4")+`) l
 ORDER BY page.at DESC, page.committed_at DESC, page.sha`, from, to, series, kinds, limit, offset)
	if err != nil {
		return nil, err
	}
	out.Commits, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (ActivityCommit, error) {
		return scanCommit(r, &out.Total)
	})
	return out, err
}

// ActivityPeople lists who took part in the commits of [from, to), most commits first.
func (s *Store) ActivityPeople(ctx context.Context, project int64, f PeopleFilter, from, to time.Time, offset, limit int) (*ActivityPeople, error) {
	var err error
	if f.src, err = s.sourceIDs(ctx, project); err != nil {
		return nil, err
	}
	f.from, f.to = &from, &to
	out := &ActivityPeople{People: []ActivityPerson{}}
	rows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+partCTE(f)+`,
names AS (  -- the name used most often in the period
    SELECT DISTINCT ON (k) k, name FROM (
        SELECT author_key k, author_name name, count(*) n FROM c GROUP BY 1, 2
        UNION ALL
        SELECT x.k, x.n, count(*) FROM c, unnest(c.coauthor_keys, c.coauthor_names) x(k, n) GROUP BY 1, 2) y
     ORDER BY k, n DESC, name),
agg AS (SELECT k, count(DISTINCT id) n FROM pf GROUP BY 1)
SELECT count(*) OVER (), names.name, COALESCE(ga.login, ''), agg.k LIKE 'ai:%', agg.k LIKE 'bot:%', agg.n
  FROM agg JOIN names USING (k) LEFT JOIN github_accounts ga ON ga.project_id = $1 AND ga.author_key = agg.k
 ORDER BY agg.n DESC, names.name, agg.k LIMIT $5 OFFSET $6`, project, nil, f.Series, f.Bots, limit, offset)
	if err != nil {
		return nil, err
	}
	out.People, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (ActivityPerson, error) {
		var p ActivityPerson
		err := r.Scan(&out.Total, &p.Name, &p.Login, &p.AI, &p.Bot, &p.Commits)
		p.Name = public(p.Name)
		return p, err
	})
	return out, err
}
