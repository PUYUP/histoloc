package server

import (
	"context"
	"net/http/httptest"
	"testing"
	"testing/fstest"
	"time"

	"github.com/gin-gonic/gin"

	"histoloc/api/internal/store"
)

func TestSurvivors(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	now := time.Date(2026, 12, 4, 12, 0, 0, 0, time.UTC)
	if _, err := st.DB.Exec(ctx, `
INSERT INTO repos (id, url, host) VALUES (902, 'https://github.com/o/old.git', 'github.com');
INSERT INTO projects (id, slug, name) VALUES (902, 'github.com/o/old', 'old'), (903, 'github.com/o/new', 'new');
INSERT INTO sources (id, project_id, repo_id, life_head) VALUES (902, 902, 902, '\xbb'), (903, 903, 902, '\xbb');
INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, status, title, author_name) VALUES (902, 'commit', '\xaa', '', 'done', 'First version', 'Ann');
INSERT INTO file_ages VALUES
 (902, 'a.php', '2010-03-01',  40, 11,  6, '\xaa', 6, E'one();\n// Ann <ann.b@mail.example.org> @see x@y'),
 (902, 'a.php', '2020-01-01',  60, 30, 20, '\xac', NULL, NULL),
 (902, 'b.php', '2009-01-01',   2,  5,  4, '\xad', 0, NULL), -- nothing but brackets
 (902, 'b.php', '2012-05-01', 100,  7, 90, '\xae', NULL, NULL),
 (902, 'c.php', '2016-12-01', 800,  1, 800, '\xaf', NULL, NULL), -- not yet ten years old
 (903, 'a.php', '2026-11-01',  10,  1, 10, '\xaf', NULL, NULL);`); err != nil {
		t.Fatal(err)
	}
	r, err := st.Survivors(ctx, 902, store.SurvivorFilter{}, now, 25)
	if err != nil {
		t.Fatal(err)
	}
	if r.Years != 10 || len(r.Options) != 5 || r.Options[4] != 15 || r.Old != 142 || r.Lines != 1002 || r.Files != 2 || len(r.List) != 2 {
		t.Fatalf("%+v", r)
	}
	if b := r.List[0]; b.Path != "b.php" || b.Old != 102 || b.Lines != 102 || b.Month.Year() != 2012 || b.From != 7 || b.To != 96 {
		t.Errorf("%+v", b)
	}
	if a := r.Oldest; a == nil || a.Path != "a.php" || a.Title != "First version" || a.Code != "one();\n// Ann <[email]> @see x@y" || a.Author != "Ann" ||
		a.URL != "https://github.com/o/old/blob/bb/a.php#L11-L16" || a.Commit != "https://github.com/o/old/commit/aa" {
		t.Errorf("%+v", r.Oldest)
	}
	if r, err = st.Survivors(ctx, 902, store.SurvivorFilter{Years: 5, OldestFirst: true}, now, 25); err != nil || len(r.List) != 3 || r.List[0].Path != "a.php" || r.List[2].Path != "c.php" || r.Old != 1002 {
		t.Errorf("oldest first: %+v %v", r, err)
	}
	if r, err = st.Survivors(ctx, 902, store.SurvivorFilter{Years: 20}, now, 25); err != nil || r.Old != 0 || r.Oldest != nil || len(r.List) != 0 {
		t.Errorf("nothing that old: %+v %v", r, err)
	}
	if r, err = st.Survivors(ctx, 903, store.SurvivorFilter{}, now, 25); err != nil || r.Years != 0 || len(r.Options) != 0 {
		t.Errorf("young project: %+v %v", r, err)
	}
	// a period of one's own: only b.php has lines from 2012, and nothing of a.php is counted
	month := func(y, m int) time.Time { return time.Date(y, time.Month(m), 1, 0, 0, 0, 0, time.UTC) }
	if r, err = st.Survivors(ctx, 902, store.SurvivorFilter{From: month(2011, 1), Before: month(2013, 1)}, now, 25); err != nil ||
		!r.Custom || r.Years != 0 || r.Old != 100 || r.Lines != 1002 || r.Files != 1 || len(r.List) != 1 || r.List[0].Old != 100 || r.List[0].Lines != 102 ||
		r.Oldest.Month.Year() != 2012 || !r.First.Equal(month(2009, 1)) {
		t.Errorf("custom period: %+v %v", r, err)
	}
	// also for projects too young for the ages
	if r, err = st.Survivors(ctx, 903, store.SurvivorFilter{From: month(2026, 11), Before: month(2026, 12)}, now, 25); err != nil || r.Old != 10 {
		t.Errorf("young project: %+v %v", r, err)
	}
	gin.SetMode(gin.TestMode)
	h := New(st, Config{}, fstest.MapFS{}).Router()
	for q, want := range map[string]int{"": 200, "?years=10&sort=oldest": 200, "?from=2012-05&to=2012-05": 200, "?years=3": 400, "?sort=x": 400,
		"?from=2012-05": 400, "?from=2013-01&to=2012-12": 400, "?from=2012-13&to=2013-01": 400, "?from=x&to=y": 400} {
		w := httptest.NewRecorder()
		h.ServeHTTP(w, httptest.NewRequest("GET", "/api/projects/902/survivors"+q, nil))
		if w.Code != want {
			t.Errorf("%s: %d %s", q, w.Code, w.Body)
		}
	}
}
