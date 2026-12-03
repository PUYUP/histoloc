package server

import (
	"context"
	"encoding/json"
	"net/http/httptest"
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
		r.ServeHTTP(w, httptest.NewRequest("GET", "/api/projects/901/activity"+path, nil))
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
