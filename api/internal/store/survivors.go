package store

import (
	"context"
	"encoding/hex"
	"regexp"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/repourl"
)

// Old code that is still there. "Still there" is all the history can tell: whether it runs is not
// in the repository's past.

// Old files are full of their authors' addresses. The page does not repeat them.
var address = regexp.MustCompile(`[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}`)

// public is a name or a title as the site may show it. Some people committed under their address
// (thousands in Chromium, from its Subversion days): what is before the @ still tells who it was.
func public(s string) string {
	return address.ReplaceAllStringFunc(s, func(a string) string { return a[:strings.IndexByte(a, '@')] })
}

// SurvivorYears are the ages that can be asked for.
var SurvivorYears = []int{1, 2, 5, 10, 15, 20}

type OldFile struct {
	Series string    `json:"series"`
	Path   string    `json:"path"`
	Old    int64     `json:"old"`   // lines written before the cut
	Lines  int64     `json:"lines"` // all lines of the file
	Month  time.Time `json:"month"` // when its oldest block was written
	From   int       `json:"from"`  // that block, line numbers as of today's code
	To     int       `json:"to"`
	URL    string    `json:"url,omitempty"` // to the block
	Title  string    `json:"title"`         // of the commit that wrote it
	Author string    `json:"author"`
	Commit string    `json:"commit,omitempty"` // its page
	Code   string    `json:"code,omitempty"`   // first lines of the block, when they were read
}

type Survivors struct {
	Years   int       `json:"years"`   // 0 = the project has nothing old enough to ask for
	Options []int     `json:"options"` // ages with anything left
	From    time.Time `json:"from"`    // lines written from this day on ...
	Before  time.Time `json:"before"`  // ... and before this one count as old
	First   time.Time `json:"first"`   // month of the oldest line there is
	Custom  bool      `json:"custom"`  // a period was asked for, not an age
	Old     int64     `json:"old"`
	Lines   int64     `json:"lines"`
	Files   int64     `json:"files"` // files with old lines
	Oldest  *OldFile  `json:"oldest"`
	List    []OldFile `json:"list"`
}

// SurvivorFilter chooses lines by age or, with Before set, by when they were written.
type SurvivorFilter struct {
	Years        int       // at least so old; 0 = 10, or what the project's age allows
	From, Before time.Time // first days of months
	OldestFirst  bool
}

// Survivors finds what is left of the code from back then.
func (s *Store) Survivors(ctx context.Context, project int64, q SurvivorFilter, now time.Time, limit int) (*Survivors, error) {
	out := &Survivors{Options: []int{}, List: []OldFile{}}
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}
	// the project may be younger than its repository
	ages := `a AS (SELECT fa.* FROM file_ages fa JOIN sources so ON so.id = fa.source_id
       WHERE fa.source_id IN (` + src + `) AND (so.sample_since IS NULL OR fa.month >= date_trunc('month', so.sample_since)))`
	var first *time.Time
	if err := s.DB.QueryRow(ctx, `WITH `+ages+` SELECT min(month) FROM a`).Scan(&first); err != nil || first == nil {
		return out, err
	}
	out.First = *first
	now = now.UTC()
	before := func(y int) time.Time { return time.Date(now.Year()-y, now.Month(), 1, 0, 0, 0, 0, time.UTC) }
	for _, y := range SurvivorYears {
		if first.Before(before(y)) {
			out.Options = append(out.Options, y)
			if q.Years == 0 && y <= 10 {
				out.Years = y
			}
		}
	}
	if q.Years != 0 {
		out.Years = q.Years
	}
	if out.Custom = !q.Before.IsZero(); out.Custom {
		out.Years, out.From, out.Before = 0, q.From, q.Before
	} else if out.Years == 0 {
		return out, nil
	} else {
		out.From, out.Before = out.First, before(out.Years)
	}

	if err := s.DB.QueryRow(ctx, `WITH `+ages+`
SELECT COALESCE(sum(lines), 0)::bigint, COALESCE(sum(lines) FILTER (WHERE month >= $1 AND month < $2), 0)::bigint,
       count(DISTINCT (source_id, path)) FILTER (WHERE month >= $1 AND month < $2) FROM a`, out.From, out.Before).Scan(&out.Lines, &out.Old, &out.Files); err != nil {
		return nil, err
	}
	const good = `COALESCE(block_code >= 2, block_lines >= 3)`
	// a block should have something to read; where its content is not known, three lines must do
	list := func(order string, limit int) ([]OldFile, error) {
		rows, err := s.DB.Query(ctx, `WITH `+ages+`,
f AS (SELECT source_id, path, sum(lines)::bigint lines, sum(lines) FILTER (WHERE month >= $1 AND month < $2)::bigint old FROM a GROUP BY 1, 2),
b AS (SELECT DISTINCT ON (source_id, path) * FROM a WHERE month >= $1 AND month < $2 ORDER BY source_id, path, `+good+` DESC, month),
top AS (SELECT f.source_id, f.path, f.old, f.lines, b.month, b.block_start, b.block_lines, b.block_sha, b.block_code, b.block_text
          FROM f JOIN b USING (source_id, path) ORDER BY `+order+`, f.source_id, f.path LIMIT $3)
SELECT so.series, top.path, top.old, top.lines, top.month, top.block_start, top.block_start + top.block_lines - 1,
       COALESCE(p.title, ''), COALESCE(p.author_name, ''), r.url, so.life_head, top.block_sha, COALESCE(top.block_text, '')
  FROM top JOIN sources so ON so.id = top.source_id JOIN repos r ON r.id = so.repo_id
  LEFT JOIN LATERAL (SELECT title, author_name FROM churn_pairs p WHERE p.source_id = top.source_id AND p.kind IN ('commit', 'side')
                        AND p.snapshot_id IS NULL AND p.new_sha = top.block_sha LIMIT 1) p ON true
 ORDER BY `+order+`, top.source_id, top.path`, out.From, out.Before, limit)
		if err != nil {
			return nil, err
		}
		return pgx.CollectRows(rows, func(r pgx.CollectableRow) (OldFile, error) {
			var f OldFile
			var repo string
			var head, sha []byte
			err := r.Scan(&f.Series, &f.Path, &f.Old, &f.Lines, &f.Month, &f.From, &f.To, &f.Title, &f.Author, &repo, &head, &sha, &f.Code)
			if len(head) > 0 {
				f.URL = repourl.LinesURL(repo, hex.EncodeToString(head), f.Path, f.From, f.To)
			}
			f.Title, f.Author = public(f.Title), public(f.Author)
			f.Code = address.ReplaceAllString(f.Code, "[email]")
			f.Commit = repourl.CommitURL(repo, hex.EncodeToString(sha))
			return f, err
		})
	}
	const oldest = good + ` DESC, month, block_code DESC NULLS LAST, block_lines DESC`
	order := "old DESC, month"
	if q.OldestFirst {
		order = oldest
	}
	if out.List, err = list(order, limit); err != nil {
		return nil, err
	}
	top, err := list(oldest, 1)
	if len(top) > 0 {
		out.Oldest = &top[0]
	}
	return out, err
}
