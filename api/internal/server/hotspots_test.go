package server

import (
	"context"
	"reflect"
	"slices"
	"testing"

	"histoloc/api/internal/store"
)

// A file that was moved is one hotspot, under the name it has today.
func TestHotspotsFollowMoves(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	if _, err := st.DB.Exec(ctx, `
INSERT INTO repos (id, url, host) VALUES (900, 'https://github.com/o/moved.git', 'github.com');
INSERT INTO projects (id, slug, name) VALUES (900, 'github.com/o/moved', 'moved');
INSERT INTO sources (id, project_id, repo_id) VALUES (900, 900, 900);
INSERT INTO churn_pairs (id, source_id, kind, new_sha, base_sha, committed_at, status, author_key, author_name)
SELECT 9000 + i, 900, 'commit', decode(lpad(i::text, 40, '0'), 'hex'), '', '2020-01-01'::timestamptz + i * interval '1 day', 'done',
       'n:' || (ARRAY['ann', 'ben', 'cleo'])[i], (ARRAY['Ann', 'Ben', 'Cleo'])[i]
  FROM generate_series(1, 3) i;
INSERT INTO churn_files (pair_id, path, component, kind, language, status, lines_added, lines_removed) VALUES
 (9001, 'a.php', '(a)', 'src', 'PHP', 'A', 10, 0),
 (9002, 'src/a.php', 'a', 'src', 'PHP', 'R', 0, 0),
 (9003, 'src/a.php', 'a', 'src', 'PHP', 'M', 5, 2),
 (9003, 'b.php', '(b)', 'src', 'PHP', 'A', 7, 0);
INSERT INTO file_names VALUES (900, 'a.php', 'src/a.php');`); err != nil {
		t.Fatal(err)
	}
	get := func(limit int) []store.Hotspot {
		t.Helper()
		hs, err := st.Hotspots(ctx, 900, store.PeopleFilter{Kinds: []string{"src", "tests"}}, limit)
		if err != nil {
			t.Fatal(err)
		}
		return hs
	}
	hs := get(10)
	// the way big projects are read gives the same
	limit := store.BigProject
	store.BigProject = 0
	big := get(10)
	store.BigProject = limit
	if !reflect.DeepEqual(hs, big) {
		t.Errorf("as a big project: %+v, not %+v", big, hs)
	}
	if len(hs) != 2 {
		t.Fatalf("%+v", hs)
	}
	if h := hs[0]; h.Path != "src/a.php" || h.Component != "a" || h.Commits != 3 || h.Authors != 3 || h.Added != 15 || h.Removed != 2 ||
		!h.Exists || h.MovedTo != "" || !slices.Equal(h.Former, []string{"a.php"}) {
		t.Errorf("%+v", h)
	}
	if h := hs[1]; h.Path != "b.php" || h.Commits != 1 || h.Authors != 1 || len(h.Former) != 0 {
		t.Errorf("%+v", h)
	}
}
