package server

import (
	"context"
	"encoding/json"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/gin-gonic/gin"

	"histoloc/api/internal/store"
)

// The lists behind a bar must add up to the bar, with every filter.
func TestActivityLists(t *testing.T) {
	gin.SetMode(gin.TestMode)
	st := testStore(t)
	ctx := context.Background()
	if _, err := st.DB.Exec(ctx, `
INSERT INTO repos (id, url, host) VALUES (901, 'https://github.com/o/act.git', 'github.com');
INSERT INTO projects (id, slug, name) VALUES (901, 'github.com/o/act', 'act');
INSERT INTO sources (id, project_id, repo_id) VALUES (901, 901, 901);
INSERT INTO github_accounts (project_id, author_key, login) VALUES (901, 'n:ann', 'ann-gh');
-- 60 commits by Ann on 29 and 30 June, then July: Ann with Claude, a bot, a merge, Claude alone
INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, committed_at, status, author_key, author_name, title)
SELECT 901, 'commit', decode(lpad(to_hex(i), 40, '0'), 'hex'), '', '2026-06-29'::timestamptz + i * interval '45 minutes', 'done', 'n:ann', 'Ann', 'Change ' || i
  FROM generate_series(0, 59) i;
INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, committed_at, status, author_key, author_name, author_bot, is_merge, coauthor_keys, coauthor_names, title) VALUES
 (901, 'side',   '\xaa', '', '2026-07-01 00:00Z', 'done', 'n:ann', 'Ann', false, false, '{ai:claude,n:ann}', '{Claude,Ann}', 'With help'),
 (901, 'commit', '\xab', '', '2026-07-02 00:00Z', 'done', 'bot:d', 'dependabot', true, false, '{}', '{}', 'Bump'),
 (901, 'commit', '\xac', '', '2026-07-03 00:00Z', 'done', 'n:ben', 'Ben', false, true, '{}', '{}', 'Merge'),
 (901, 'commit', '\xad', '', '2026-07-04 00:00Z', 'done', 'ai:claude', 'Claude', false, false, '{}', '{}', NULL);`); err != nil {
		t.Fatal(err)
	}
	r := New(st, Config{}, fstest.MapFS{}).Router()
	get := func(path string, code int, v any) {
		t.Helper()
		w := httptest.NewRecorder()
		r.ServeHTTP(w, httptest.NewRequest("GET", strings.Replace("/api/projects/901/activity"+path, "/activity/..", "", 1), nil))
		if w.Code != code {
			t.Fatalf("%s: %d %s", path, w.Code, w.Body)
		}
		if v != nil {
			if err := json.Unmarshal(w.Body.Bytes(), v); err != nil {
				t.Fatal(err)
			}
		}
	}
	for _, bucket := range []string{"week", "month", "quarter", "year"} {
		for _, filter := range []string{"", "&bots=1", "&ai=0", "&algo=myers", "&bots=1&ai=0"} {
			var bars []store.ActivityBucket
			q := "?bucket=" + bucket + filter
			get(q, 200, &bars)
			if len(bars) == 0 {
				t.Fatal("no bars")
			}
			for _, b := range bars {
				var c store.ActivityCommits
				var p store.ActivityPeople
				at := "&at=" + b.At.Format("2006-01-02")
				get("/commits"+q+at, 200, &c)
				get("/people"+q+at, 200, &p)
				if c.Total != b.Commits || p.Total != b.Authors || int64(len(p.People)) != b.Authors {
					t.Errorf("%s: bar %+v, lists %d commits and %d people", q+at, b, c.Total, p.Total)
				}
			}
		}
	}

	// churn: merges and bots count there, and the lines of the commits add up to the bar
	if _, err := st.DB.Exec(ctx, `
INSERT INTO churn_stats (pair_id, component, kind, language, files_added, files_removed, files_modified, files_moved, lines_added, lines_removed, net_code, net_comment, net_blank)
SELECT p.id, 'x', k, 'Go', 0, 0, 1, 0, 3 + p.id % 5, p.id % 3, 0, 0, 0 FROM churn_pairs p, unnest(ARRAY['src', 'docs']) k WHERE p.source_id = 901 AND p.new_sha <> '\xad';
INSERT INTO commit_lines (source_id, sha, day, added, removed) SELECT 901, new_sha, (committed_at AT TIME ZONE 'UTC')::date - 1, 9, 1 FROM churn_pairs WHERE source_id = 901 AND NOT is_merge;
INSERT INTO commit_files (source_id, sha, path, component, kind, language, status, added, removed) SELECT 901, sha, 'a.go', 'x', 'src', 'Go', 'M', 9, 1 FROM commit_lines WHERE source_id = 901;`); err != nil {
		t.Fatal(err)
	}
	for _, bucket := range []string{"day", "week", "month", "quarter", "year"} {
		for _, filter := range []string{"&count=pr", "&count=commit", "&count=pr&kinds=src", "&algo=myers", "&algo=myers&kinds=docs"} {
			var ch store.ChurnSeries
			q := "?bucket=" + bucket + filter
			get("/../churn"+q, 200, &ch)
			if len(ch.Buckets) == 0 {
				t.Fatal("no bars")
			}
			for _, b := range ch.Buckets {
				var n, added, removed int64
				for {
					var c store.ActivityCommits
					get("/../churn/commits"+q+"&series=main&at="+b.At.UTC().Format("2006-01-02")+"&offset="+strconv.FormatInt(n, 10), 200, &c)
					for _, x := range c.Commits {
						added, removed = added+x.Added, removed+x.Removed
					}
					if n += int64(len(c.Commits)); len(c.Commits) == 0 || n >= c.Total {
						break
					}
				}
				if n != b.Commits || added != b.Added || removed != b.Removed {
					t.Errorf("%s: bar %+v, list %d commits +%d -%d", q, b, n, added, removed)
				}
			}
		}
	}

	// the same commit has the same lines in both lists
	for _, filter := range []string{"&kinds=src", "&kinds=src,docs", "&algo=myers"} {
		lines := map[string][2]int64{}
		var a, b store.ActivityCommits
		get("/../churn/commits?bucket=year&count=commit&at=2026-01-01"+filter, 200, &a)
		get("/commits?bucket=year&at=2026-01-01"+filter, 200, &b)
		for _, x := range a.Commits {
			lines[x.SHA] = [2]int64{x.Added, x.Removed}
		}
		same := 0
		for _, x := range b.Commits {
			if l, ok := lines[x.SHA]; ok {
				same++
				if l != [2]int64{x.Added, x.Removed} {
					t.Errorf("%s %s: +%d -%d in activity, %v in churn", filter, x.SHA, x.Added, x.Removed, l)
				}
			}
		}
		if same < 40 || b.Commits[5].Added == 0 {
			t.Errorf("%s: compared %d commits, %+v", filter, same, b.Commits[5])
		}
	}

	var c, rest store.ActivityCommits
	get("/commits?bucket=month&at=2026-06-01", 200, &c)
	get("/commits?bucket=month&at=2026-06-01&offset=50", 200, &rest)
	if len(c.Commits) != 50 || len(rest.Commits) != 10 || c.Commits[0].Title != "Change 59" || rest.Commits[9].Title != "Change 0" ||
		c.Commits[0].URL != "https://github.com/o/act/commit/000000000000000000000000000000000000003b" {
		t.Errorf("%d + %d, %+v", len(c.Commits), len(rest.Commits), c.Commits[0])
	}
	get("/commits?bucket=month&at=2026-07-01", 200, &c)
	if c.Total != 2 || c.Commits[0].Title != "" || len(c.Commits[0].CoAuthors) != 0 || c.Commits[1].Title != "With help" ||
		len(c.Commits[1].CoAuthors) != 1 || c.Commits[1].CoAuthors[0] != "Claude" {
		t.Errorf("%+v", c)
	}
	var p store.ActivityPeople
	get("/people?bucket=month&at=2026-07-01", 200, &p)
	if p.Total != 2 || p.People[0].Name != "Claude" || !p.People[0].AI || p.People[0].Commits != 2 || p.People[1].Login != "ann-gh" {
		t.Errorf("%+v", p)
	}
	for _, bad := range []string{"?bucket=month&at=2026-07-02", "?bucket=week&at=2026-07-01", "?bucket=day&at=2026-07-01", "?bucket=month", "?bucket=month&at=2026-07-01&offset=-1"} {
		get("/commits"+bad, 400, nil)
	}
}
