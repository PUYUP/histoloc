package server

import (
	"context"
	"testing"
)

// A release is compared with the one before it in its major, the first of a major with the major before.
func TestReleaseComparisons(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	if _, err := st.DB.Exec(ctx, `
INSERT INTO repos (id, url, host) VALUES (906, 'https://github.com/o/rel.git', 'github.com');
INSERT INTO projects (id, slug, name) VALUES (906, 'github.com/o/rel', 'rel');
INSERT INTO sources (id, project_id, repo_id) VALUES (906, 906, 906);
INSERT INTO snapshots (id, source_id, kind, ref_name, commit_sha, committed_at, v_major, status) VALUES
 (9061, 906, 'tag', 'v1.0', '\x01', '2020-01-01', 1, 'done'), (9062, 906, 'tag', 'v2.0-beta', '\x02', '2020-02-01', 2, 'done'),
 (9063, 906, 'tag', 'v2.0', '\x03', '2020-03-01', 2, 'done'), (9064, 906, 'tag', 'v3.0', '\x04', '2020-04-01', 3, 'done');
INSERT INTO churn_pairs (id, source_id, kind, new_sha, base_sha, snapshot_id, base_snapshot_id, status) VALUES
 (9061, 906, 'major', '\x03', '\x01', 9063, 9061, 'done'), (9062, 906, 'prev', '\x03', '\x02', 9063, 9062, 'done'),
 (9063, 906, 'major', '\x04', '\x03', 9064, 9063, 'done');
INSERT INTO churn_stats (pair_id, component, kind, language, files_added, files_removed, files_modified, files_moved, lines_added, lines_removed, net_code, net_comment, net_blank)
SELECT id, 'x', 'src', 'Go', 0, 0, 1, 0, id - 9060, 0, 0, 0, 0 FROM churn_pairs WHERE source_id = 906;`); err != nil {
		t.Fatal(err)
	}
	ps, err := st.Series(ctx, 906, []string{"tag"})
	if err != nil || len(ps) != 4 {
		t.Fatal(ps, err)
	}
	if ps[0].Added != nil || ps[2].Added == nil || *ps[2].Added != 2 || *ps[2].BaseRef != "v2.0-beta" || ps[3].Added == nil || *ps[3].Added != 3 || *ps[3].BaseRef != "v2.0" {
		t.Errorf("%+v", ps)
	}
}
