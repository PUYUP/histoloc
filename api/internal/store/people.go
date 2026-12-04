package store

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/repourl"
)

// PeopleFilter narrows contributor, activity and hotspot queries.
type PeopleFilter struct {
	Since  *time.Time // nil = all time
	Series string     // "" = every series of the project
	Kinds  []string   // src, tests, vendor, docs, other (lines only)
	Bots   bool       // include automation accounts
	HideAI bool       // leave out AI coding agents (Amp, Claude, Copilot, ...)
	Myers  bool       // git's own line counts instead of ours; see ChurnMyers
	src    string     // ids of the project's sources, see sourceIDs
	from   *time.Time // only commits of [from, to), see activity.go
	to     *time.Time
}

// sourceIDs lists the sources of a project for use in SQL text ("4,5"; numbers from our own
// database). With the numbers in front of it Postgres knows how few rows a small project has and
// uses an index; with a join it expected an average project and read all of Chromium every time.
func (s *Store) sourceIDs(ctx context.Context, project int64) (string, error) {
	var ids string
	err := s.DB.QueryRow(ctx, `SELECT COALESCE(string_agg(id::text, ',' ORDER BY id), '0') FROM sources WHERE project_id = $1`, project).Scan(&ids)
	return ids, err
}

// personID hides the identity key (derived from an email) behind an opaque hash.
func personID(key string) string {
	h := sha256.Sum256([]byte("histoloc:" + key))
	return hex.EncodeToString(h[:6])
}

// partCTE: everyone who took part in each commit of "c" - the author and every
// Co-authored-by (as GitHub counts contributions).
// The AI filter is a fixed fragment chosen by a bool, never user text.
func partCTE(f PeopleFilter) string {
	ai := ""
	if f.HideAI {
		ai = " AND k NOT LIKE 'ai:%'"
	}
	return `,
part AS (
    SELECT c.id, c.author_key AS k, true AS is_author, c.committed_at FROM c
    UNION ALL
    SELECT c.id, ck, false, c.committed_at FROM c, unnest(c.coauthor_keys) ck WHERE ck <> c.author_key),
pf AS (SELECT * FROM part WHERE ($4 OR k NOT LIKE 'bot:%')` + ai + `)`
}

const kindCase = `CASE WHEN cs.kind IN ('src', 'tests', 'vendor', 'docs') THEN cs.kind ELSE 'other' END`

// authored selects commits that count for people: every non-merge commit that reached the
// branch (first-parent non-merges + commits merged in). Merge commits are excluded so the
// person who merged a PR is not credited with its contents.
const authored = `((p.kind = 'commit' AND NOT p.is_merge) OR p.kind = 'side')`

// commitsCTE selects the project's analysed authored commits matching the filter as "c". With
// Myers a commit belongs to its author's calendar day, as in ChurnMyers.
func commitsCTE(f PeopleFilter) string {
	at, join := "p.committed_at", ""
	if f.Myers {
		at = "COALESCE(cl.day::timestamp AT TIME ZONE 'UTC', p.committed_at)"
		join = "LEFT JOIN commit_lines cl ON cl.source_id = p.source_id AND cl.sha = p.new_sha"
	}
	period := ""
	if f.from != nil && f.to != nil {
		const layout = "2006-01-02 15:04:05Z"
		period = ` AND ` + at + ` >= '` + f.from.UTC().Format(layout) + `' AND ` +
			at + ` < '` + f.to.UTC().Format(layout) + `'`
	}
	return `
c AS (
    SELECT p.id, p.source_id, p.author_key, p.author_name, p.author_bot, p.coauthor_keys, p.coauthor_names, p.ai_tools, ` + at + ` committed_at
      FROM churn_pairs p JOIN sources so ON so.id = p.source_id ` + join + `
     WHERE p.source_id IN (` + f.src + `) AND so.project_id = $1 AND ` + authored + ` AND p.status = 'done' AND p.author_key IS NOT NULL
       AND ($2::timestamptz IS NULL OR p.committed_at >= $2)
       AND ($3 = '' OR so.series = $3)
       AND ($4 OR NOT p.author_bot)` + period + `)`
}

// statsTable and filesTable are churn_stats and churn_files, or the same columns from git's own
// counts ($1 = project). There net_code is added - removed lines.
func statsTable(f PeopleFilter) string {
	if !f.Myers {
		return "churn_stats"
	}
	return `(SELECT pair_id, component, kind, lines_added, lines_removed, lines_added - lines_removed net_code FROM ` + filesTable(f) + ` x)`
}

func filesTable(f PeopleFilter) string {
	if !f.Myers {
		return "churn_files"
	}
	return `(SELECT mp.id pair_id, mf.path, mf.component, mf.kind, mf.status, mf.added lines_added, mf.removed lines_removed
               FROM commit_files mf JOIN churn_pairs mp ON mp.source_id = mf.source_id AND mp.new_sha = mf.sha AND mp.kind IN ('commit', 'side')
              WHERE mf.source_id IN (` + f.src + `) AND mp.source_id IN (` + f.src + `))`
}

type Contributor struct {
	ID         string    `json:"id"`
	Name       string    `json:"name"`
	Bot        bool      `json:"bot"`
	AI         bool      `json:"ai"`
	Commits    int64     `json:"commits"`
	AsAuthor   int64     `json:"as_author"`
	CoAuthored int64     `json:"co_authored"`
	Added      int64     `json:"added"`
	Removed    int64     `json:"removed"`
	NetCode    int64     `json:"net_code"`
	First      time.Time `json:"first"`
	Last       time.Time `json:"last"`
	Components []string  `json:"components"`      // where most of their lines went
	Login      string    `json:"login,omitempty"` // GitHub account, when GitHub links their commits to one
	key        string
}

type Contributors struct {
	People  []Contributor `json:"people"`
	Total   int64         `json:"total"`   // distinct people in the period
	Commits int64         `json:"commits"` // commits in the period
}

// Keys are the identity keys of the people, in order. They are derived from names and must not
// leave the server.
func (c *Contributors) Keys() []string {
	keys := make([]string, len(c.People))
	for i, p := range c.People {
		keys[i] = p.key
	}
	return keys
}

func (c *Contributors) SetKeys(keys []string) error {
	if len(keys) != len(c.People) {
		return fmt.Errorf("%d keys for %d people", len(keys), len(c.People))
	}
	for i := range c.People {
		c.People[i].key = keys[i]
	}
	return nil
}

func (s *Store) Contributors(ctx context.Context, project int64, f PeopleFilter, sortBy string, limit int) (*Contributors, error) {
	var err error
	if f.src, err = s.sourceIDs(ctx, project); err != nil {
		return nil, err
	}
	order := "commits DESC, added DESC"
	if sortBy == "lines" {
		order = "added + removed DESC, commits DESC"
	}
	// ours: lines belong to the author; with Myers, as on GitHub, to every co-author as well
	credited := "FILTER (WHERE pf.is_author)"
	if f.Myers {
		credited = ""
	}
	out := &Contributors{People: []Contributor{}}
	keys := []string{}
	rows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+partCTE(f)+`,
lines AS (
    SELECT cs.pair_id,
           sum(cs.lines_added) FILTER (WHERE `+kindCase+` = ANY($5)) a,
           sum(cs.lines_removed) FILTER (WHERE `+kindCase+` = ANY($5)) r,
           sum(cs.net_code) FILTER (WHERE `+kindCase+` = ANY($5)) n
      FROM `+statsTable(f)+` cs WHERE cs.pair_id IN (SELECT id FROM c) GROUP BY 1),
names AS (  -- the name a person used most often over ALL history, as author or co-author
    SELECT DISTINCT ON (k) k, name FROM (
        SELECT p.author_key k, p.author_name name, count(*) n
          FROM churn_pairs p JOIN sources so ON so.id = p.source_id
         WHERE p.source_id IN (`+f.src+`) AND so.project_id = $1 AND `+authored+` AND p.author_key IN (SELECT k FROM pf)
         GROUP BY 1, 2
        UNION ALL
        SELECT x.ck, x.cn, count(*)
          FROM churn_pairs p JOIN sources so ON so.id = p.source_id, unnest(p.coauthor_keys, p.coauthor_names) AS x(ck, cn)
         WHERE p.source_id IN (`+f.src+`) AND so.project_id = $1 AND `+authored+` AND x.ck IN (SELECT k FROM pf)
         GROUP BY 1, 2) y
     ORDER BY k, n DESC),
agg AS (
    SELECT pf.k, count(DISTINCT pf.id) commits,
           count(*) FILTER (WHERE pf.is_author) as_author, count(*) FILTER (WHERE NOT pf.is_author) as_co,
           COALESCE(sum(l.a) `+credited+`, 0)::bigint added,
           COALESCE(sum(l.r) `+credited+`, 0)::bigint removed,
           COALESCE(sum(l.n) `+credited+`, 0)::bigint net,
           min(pf.committed_at) first, max(pf.committed_at) last
      FROM pf LEFT JOIN lines l ON l.pair_id = pf.id GROUP BY 1)
SELECT agg.k, names.name, agg.k LIKE 'bot:%', agg.k LIKE 'ai:%', agg.commits, agg.as_author, agg.as_co, agg.added, agg.removed, agg.net,
       agg.first, agg.last, count(*) OVER (), (SELECT count(*) FROM c)
  FROM agg JOIN names USING (k)
 ORDER BY `+order+` LIMIT $6`, project, f.Since, f.Series, f.Bots, f.Kinds, limit)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var p Contributor
		if err := rows.Scan(&p.key, &p.Name, &p.Bot, &p.AI, &p.Commits, &p.AsAuthor, &p.CoAuthored, &p.Added, &p.Removed, &p.NetCode,
			&p.First, &p.Last, &out.Total, &out.Commits); err != nil {
			rows.Close()
			return nil, err
		}
		p.ID, p.Name = personID(p.key), public(p.Name)
		p.Components = []string{}
		out.People = append(out.People, p)
		keys = append(keys, p.key)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if len(keys) == 0 {
		return out, nil
	}
	// top 3 components per person by lines touched
	crows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+partCTE(f)+`
SELECT k, component FROM (
    SELECT pf.k, cs.component, row_number() OVER (PARTITION BY pf.k ORDER BY sum(cs.lines_added + cs.lines_removed) DESC) rn
      FROM pf JOIN `+statsTable(f)+` cs ON cs.pair_id = pf.id
     WHERE pf.k = ANY($5) AND cs.lines_added + cs.lines_removed > 0
     GROUP BY pf.k, cs.component) x
 WHERE rn <= 3 ORDER BY k, rn`, project, f.Since, f.Series, f.Bots, keys)
	if err != nil {
		return nil, err
	}
	defer crows.Close()
	idx := map[string]int{}
	for i, p := range out.People {
		idx[p.key] = i
	}
	for crows.Next() {
		var k, comp string
		if err := crows.Scan(&k, &comp); err != nil {
			return nil, err
		}
		if i, ok := idx[k]; ok {
			out.People[i].Components = append(out.People[i].Components, comp)
		}
	}
	return out, crows.Err()
}

type ActivityBucket struct {
	At         time.Time `json:"at"`
	Commits    int64     `json:"commits"`
	Authors    int64     `json:"authors"`     // distinct people committing in the period
	NewAuthors int64     `json:"new_authors"` // people whose first commit ever falls in the period
}

func (s *Store) Activity(ctx context.Context, project int64, bucket string, f PeopleFilter) ([]ActivityBucket, error) {
	var err error
	if f.src, err = s.sourceIDs(ctx, project); err != nil {
		return nil, err
	}
	rows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+partCTE(f)+`,
firsts AS (SELECT k, min(committed_at) f FROM pf GROUP BY 1),
b AS (SELECT `+truncTo("$5", "committed_at AT TIME ZONE 'UTC'")+` t, count(DISTINCT id) commits, count(DISTINCT k) authors FROM pf GROUP BY 1),
n AS (SELECT `+truncTo("$5", "f AT TIME ZONE 'UTC'")+` t, count(*) n FROM firsts GROUP BY 1)
SELECT b.t AT TIME ZONE 'UTC', b.commits, b.authors, COALESCE(n.n, 0) FROM b LEFT JOIN n USING (t) ORDER BY 1`,
		project, nil, f.Series, f.Bots, bucket)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (ActivityBucket, error) {
		var a ActivityBucket
		err := r.Scan(&a.At, &a.Commits, &a.Authors, &a.NewAuthors)
		return a, err
	})
}

type Hotspot struct {
	Series    string    `json:"series"`
	Path      string    `json:"path"`
	Component string    `json:"component"`
	Commits   int64     `json:"commits"`
	Authors   int64     `json:"authors"`
	Added     int64     `json:"added"`
	Removed   int64     `json:"removed"`
	Last      time.Time `json:"last"`
	Exists    bool      `json:"exists"`        // false when the file has since been deleted
	URL       string    `json:"url,omitempty"` // the file on the repository's website; its last version when it is gone

	GoneAt   *time.Time `json:"gone_at,omitempty"`   // when it was deleted or moved
	MovedTo  string     `json:"moved_to,omitempty"`  // its new path, when that is clear
	MovedURL string     `json:"moved_url,omitempty"` // current version there
	Former   []string   `json:"former,omitempty"`    // names it had before, counted in
}

// movedRule decides whether the new file m took over the content of l.path, in the change "big"
// that removed most of it (the old file may live on as a stub for a while): same file name and
// similar size. Names like mod.rs or index.ts say nothing, so there the directory must match too.
const movedRule = `regexp_replace(m.path, '^.*/', '') = regexp_replace(l.path, '^.*/', '')
              AND m.lines_added BETWEEN big.lines_removed * 0.65 AND big.lines_removed * 1.5
              AND (l.path !~* '(^|/)(mod|lib|main|index|state|types?|utils?|helpers?|config|constants?|errors?|common|__init__|readme|package|build|makefile|cmakelists)(\.[^/]*)?$'
                   OR (substring(m.path from '([^/]+)/[^/]+$') = substring(l.path from '([^/]+)/[^/]+$')
                       AND substring(l.path from '([^/]+)/[^/]+$') NOT IN ('src', 'lib', 'app', 'include')))`

// BigProject: from so many commits on, Hotspots reads all changes there are instead of looking up
// those of each commit.
var BigProject = 300000

// hotspotsSQL: what there is to count differs a thousandfold between projects, and Postgres
// misjudges it (it expects far too many changes per commit). So the way to the changes is fixed
// here: commit by commit through the index, or for a big project the whole table at once.
func hotspotsSQL(f PeopleFilter, big bool) string {
	with := func(table, id, cond string) string {
		if big {
			return ` JOIN ` + table + ` cf ON cf.pair_id = ` + id + ` AND ` + cond
		}
		return `, LATERAL (SELECT * FROM ` + table + ` cf WHERE cf.pair_id = ` + id + ` AND ` + cond + ` OFFSET 0) cf`
	}
	const kind = `(cf.kind = ANY($5) OR ('other' = ANY($5) AND cf.kind NOT IN ('src', 'tests', 'vendor', 'docs')))`
	commits := commitsCTE(f)
	if big { // kept aside, the list of commits can only be read by one process
		commits = strings.Replace(commits, "c AS (", "c AS NOT MATERIALIZED (", 1)
	}
	return `WITH ` + commits + partCTE(f) + `,
per_name AS (  -- changes per name a file has had, and the name it has now
    SELECT x.source_id, x.path any_path, COALESCE(fn.now_path, x.path) path, x.n, x.lines
      FROM (SELECT c.source_id, cf.path, count(*) n, sum(cf.lines_added) + sum(cf.lines_removed) lines
              FROM c` + with(filesTable(f), "c.id", kind) + `
             GROUP BY 1, 2) x
      LEFT JOIN file_names fn ON fn.source_id = x.source_id AND fn.path = x.path AND fn.source_id IN (` + f.src + `)),
near AS (  -- A commit that moves a file counts twice here, under both names, so this is a little too
           -- high for some: take more than asked for and count those exactly. Counting every file
           -- exactly means sorting all changes there are, minutes for Chromium.
    SELECT source_id, path FROM per_name GROUP BY 1, 2 ORDER BY sum(n) DESC, sum(lines) DESC LIMIT $6 * 4 + 50),
hits AS MATERIALIZED (  -- every change to those
    SELECT x.*, n.path
      FROM (SELECT c.source_id, c.committed_at, cf.pair_id, cf.path any_path, cf.component, cf.status, cf.lines_added, cf.lines_removed
              FROM c` + with(filesTable(f), "c.id", kind) + ` OFFSET 0) x
      JOIN (SELECT DISTINCT ON (source_id, any_path) source_id, any_path, path -- they are distinct; this tells Postgres
              FROM per_name JOIN near USING (source_id, path)) n USING (source_id, any_path)),
files AS (  -- a file that was moved counts under the name it has now, with everything before the move
    SELECT so.id source_id, so.series, h.path,
           (array_agg(h.component ORDER BY h.committed_at DESC, h.any_path <> h.path))[1] component,
           count(DISTINCT h.pair_id) commits,
           sum(h.lines_added)::bigint added, sum(h.lines_removed)::bigint removed,
           max(h.committed_at) last,
           (array_agg(h.status ORDER BY h.committed_at DESC, h.any_path <> h.path))[1] last_status
      FROM hits h JOIN sources so ON so.id = h.source_id
     GROUP BY so.id, so.series, h.path
     ORDER BY count(DISTINCT h.pair_id) DESC, sum(h.lines_added) + sum(h.lines_removed) DESC LIMIT $6),
names AS (  -- every name of the top files
    SELECT source_id, path, path any_path FROM files
    UNION ALL
    SELECT f.source_id, f.path, fn.path FROM files f JOIN file_names fn ON fn.source_id = f.source_id AND fn.now_path = f.path),
people AS (  -- authors and co-authors who touched each of the top files
    SELECT f.series, f.path, count(DISTINCT pf.k) n
      FROM files f JOIN hits h USING (source_id, path) JOIN pf ON pf.id = h.pair_id
     GROUP BY 1, 2),
latest AS (  -- the last change on the main line by anyone, whatever the filter: that version is the current one
    SELECT DISTINCT ON (f.series, f.path) f.series, f.path, f.source_id, x.id pair_id, r.url, so.path_prefixes, x.status, x.committed_at,
           CASE WHEN x.status = 'D' THEN x.base_sha ELSE x.new_sha END sha
      FROM (SELECT p.id, p.source_id, p.committed_at, p.base_sha, p.new_sha, cf.path, cf.status
              FROM churn_pairs p` + with("churn_files", "p.id", "true") + `
             WHERE p.source_id IN (` + f.src + `) AND p.kind = 'commit' AND p.status = 'done'
               AND ($2::timestamptz IS NULL OR p.committed_at >= $2) -- they were changed since then
            OFFSET 0) x
      JOIN files f USING (source_id, path) JOIN sources so ON so.id = f.source_id JOIN repos r ON r.id = so.repo_id
     ORDER BY f.series, f.path, x.committed_at DESC, x.id),
moved AS (  -- where the content of a deleted file went: see movedRule
    SELECT l.series, l.path, mv.path to_path, big.committed_at moved_at,
           (SELECT CASE WHEN cf.status = 'D' THEN p.base_sha ELSE p.new_sha END
              FROM churn_files cf JOIN churn_pairs p ON p.id = cf.pair_id
             WHERE cf.path = mv.path AND p.source_id = l.source_id AND p.kind = 'commit' AND p.status = 'done'
             ORDER BY p.committed_at DESC, p.id LIMIT 1) to_sha
      FROM latest l
     CROSS JOIN LATERAL (
           SELECT d.pair_id, d.lines_removed, p.committed_at FROM churn_files d JOIN churn_pairs p ON p.id = d.pair_id
            WHERE d.path = l.path AND p.source_id = l.source_id AND p.kind = 'commit' AND p.status = 'done'
            ORDER BY d.lines_removed DESC, p.committed_at DESC LIMIT 1) big
     CROSS JOIN LATERAL (
           SELECT min(m.path) path FROM churn_files m
            WHERE m.pair_id = big.pair_id AND m.status = 'A' AND ` + movedRule + `
           HAVING count(*) = 1) mv
     WHERE l.status = 'D')
SELECT f.series, f.path, f.component, f.commits, COALESCE(pe.n, 0), f.added, f.removed, f.last,
       COALESCE(l.status, f.last_status) <> 'D', COALESCE(l.url, ''), l.sha,
       -- paths are relative to the source's directory; when that directory has moved over time
       -- (Laravel 1-3), the scans around that day know which one it was
       COALESCE(CASE WHEN cardinality(l.path_prefixes) = 1 THEN l.path_prefixes[1] ELSE COALESCE(
           (SELECT sn.metrics->>'prefix' FROM snapshots sn WHERE sn.source_id = l.source_id AND sn.metrics->>'prefix' IS NOT NULL
               AND sn.committed_at >= l.committed_at ORDER BY sn.committed_at LIMIT 1),
           (SELECT sn.metrics->>'prefix' FROM snapshots sn WHERE sn.source_id = l.source_id AND sn.metrics->>'prefix' IS NOT NULL
               AND sn.committed_at < l.committed_at ORDER BY sn.committed_at DESC LIMIT 1)) END, ''),
       CASE WHEN l.status = 'D' THEN COALESCE(m.moved_at, l.committed_at) END, COALESCE(m.to_path, ''), m.to_sha,
       ARRAY(SELECT n.any_path FROM names n WHERE n.source_id = f.source_id AND n.path = f.path AND n.any_path <> f.path ORDER BY 1)
  FROM files f LEFT JOIN people pe USING (series, path) LEFT JOIN latest l USING (series, path) LEFT JOIN moved m USING (series, path)
 ORDER BY f.commits DESC, f.added + f.removed DESC`
}

func (s *Store) Hotspots(ctx context.Context, project int64, f PeopleFilter, limit int) ([]Hotspot, error) {
	var err error
	if f.src, err = s.sourceIDs(ctx, project); err != nil {
		return nil, err
	}
	var big bool
	if err := s.DB.QueryRow(ctx, `SELECT count(*) > $2 FROM churn_pairs WHERE source_id IN (`+f.src+`) AND kind IN ('commit', 'side')
       AND ($1::timestamptz IS NULL OR committed_at >= $1)`, f.Since, BigProject).Scan(&big); err != nil {
		return nil, err
	}
	tx, err := s.DB.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback(ctx)
	if big { // room for two million file names
		// and no sorting or looking up of sixteen million changes
		for _, set := range []string{`work_mem = '64MB'`, `enable_mergejoin = off`, `enable_memoize = off`} {
			if _, err := tx.Exec(ctx, `SET LOCAL `+set); err != nil {
				return nil, err
			}
		}
	}
	if _, err := tx.Exec(ctx, `SET LOCAL jit = off`); err != nil {
		return nil, err
	}
	rows, err := tx.Query(ctx, hotspotsSQL(f, big),
		project, f.Since, f.Series, f.Bots, f.Kinds, limit)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (Hotspot, error) {
		var h Hotspot
		var repo, prefix string
		var sha, movedSHA []byte
		err := r.Scan(&h.Series, &h.Path, &h.Component, &h.Commits, &h.Authors, &h.Added, &h.Removed, &h.Last, &h.Exists, &repo, &sha, &prefix,
			&h.GoneAt, &h.MovedTo, &movedSHA, &h.Former)
		link := func(sha []byte, path string) string {
			if repo == "" || len(sha) == 0 {
				return ""
			}
			return repourl.FileURL(repo, hex.EncodeToString(sha), strings.TrimPrefix(prefix+"/"+path, "/"))
		}
		h.URL, h.MovedURL = link(sha, h.Path), link(movedSHA, h.MovedTo)
		return h, err
	})
}

// ---------------------------------------------------------------- GitHub accounts

// UnknownAccount is a contributor whose GitHub account has not been looked up (lately).
type UnknownAccount struct {
	Key     string
	RepoURL string
	Commits [][]byte // up to three of their commits: newest, middle, oldest
}

type ProjectStamp struct {
	ID    int64
	Stamp string // changes whenever a churn job of the project has ended, see ChurnStamp
}

// GitHubProjects lists projects with at least one repository on github.com.
func (s *Store) GitHubProjects(ctx context.Context) ([]ProjectStamp, error) {
	rows, err := s.DB.Query(ctx, `
SELECT so.project_id, COALESCE(max(j.finished_at)::text, '')
  FROM sources so JOIN repos r ON r.id = so.repo_id LEFT JOIN jobs j ON j.dedup_key = 'churn:' || so.id
 GROUP BY 1 HAVING bool_or(r.host = 'github.com') ORDER BY 1`)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, pgx.RowToStructByPos[ProjectStamp])
}

// UnknownAccounts returns people to look up, grouped by repository, most active first. Known
// answers expire after 30 days: accounts get renamed, and people link their email later.
func (s *Store) UnknownAccounts(ctx context.Context, project int64) ([]UnknownAccount, error) {
	rows, err := s.DB.Query(ctx, `
WITH c AS (
    SELECT p.author_key k, so.repo_id, p.new_sha,
           row_number() OVER (PARTITION BY p.author_key, so.repo_id ORDER BY p.committed_at DESC, p.id) rn,
           count(*) OVER (PARTITION BY p.author_key, so.repo_id) n
      FROM churn_pairs p JOIN sources so ON so.id = p.source_id JOIN repos r ON r.id = so.repo_id
     WHERE so.project_id = $1 AND r.host = 'github.com' AND `+authored+` AND p.author_key IS NOT NULL
       AND NOT p.author_bot AND p.author_key NOT LIKE 'ai:%'
       AND NOT EXISTS (SELECT 1 FROM github_accounts g
                        WHERE g.project_id = $1 AND g.author_key = p.author_key AND g.checked_at > now() - interval '30 days')),
per_repo AS (
    SELECT k, repo_id, n, array_agg(new_sha ORDER BY rn) FILTER (WHERE rn IN (1, (n + 1) / 2, n)) shas
      FROM c GROUP BY 1, 2, 3),
best AS (SELECT DISTINCT ON (k) * FROM per_repo ORDER BY k, n DESC, repo_id)
SELECT best.k, r.url, best.shas FROM best JOIN repos r ON r.id = best.repo_id ORDER BY r.id, best.n DESC, best.k`, project)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (UnknownAccount, error) {
		var u UnknownAccount
		err := r.Scan(&u.Key, &u.RepoURL, &u.Commits)
		return u, err
	})
}

// SaveAccounts stores lookup results; nil = GitHub knows no account.
func (s *Store) SaveAccounts(ctx context.Context, project int64, logins map[string]*string) error {
	keys := make([]string, 0, len(logins))
	vals := make([]*string, 0, len(logins))
	for k, l := range logins {
		keys = append(keys, k)
		vals = append(vals, l)
	}
	_, err := s.DB.Exec(ctx, `
INSERT INTO github_accounts (project_id, author_key, login) SELECT $1, k, l FROM unnest($2::text[], $3::text[]) t(k, l)
ON CONFLICT (project_id, author_key) DO UPDATE SET login = EXCLUDED.login, checked_at = now()`, project, keys, vals)
	return err
}

// WithLogins returns a copy of c with the known GitHub logins filled in. Separate from
// Contributors because that result may come from the cache, which lookups do not invalidate.
func (s *Store) WithLogins(ctx context.Context, project int64, c *Contributors) (*Contributors, error) {
	out := *c
	out.People = append([]Contributor{}, c.People...)
	keys := make([]string, len(out.People))
	for i, p := range out.People {
		keys[i] = p.key
	}
	rows, err := s.DB.Query(ctx, `
SELECT author_key, login FROM github_accounts WHERE project_id = $1 AND author_key = ANY($2) AND login IS NOT NULL`, project, keys)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	logins := map[string]string{}
	for rows.Next() {
		var k, l string
		if err := rows.Scan(&k, &l); err != nil {
			return nil, err
		}
		logins[k] = l
	}
	for i := range out.People {
		out.People[i].Login = logins[out.People[i].key]
	}
	return &out, rows.Err()
}
