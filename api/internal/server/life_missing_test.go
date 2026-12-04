package server

import (
	"context"
	"testing"
)

// An empty life-of-code report says whether it will come.
func TestLifeMissing(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	if _, err := st.DB.Exec(ctx, `
INSERT INTO repos (id, url, host) VALUES (904, 'https://github.com/o/big.git', 'github.com');
INSERT INTO projects (id, slug, name) VALUES (904, 'github.com/o/big', 'big'), (905, 'github.com/o/none', 'none');
INSERT INTO sources (id, project_id, repo_id, life_max) VALUES (904, 904, 904, 3), (905, 905, 904, 3);
INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, status) SELECT 904, 'commit', int4send(i), '', 'done' FROM generate_series(1, 4) i;
INSERT INTO commit_edits SELECT 904, int4send(1), p, '[]' FROM generate_series(0, 1) p;`); err != nil {
		t.Fatal(err)
	}
	r, err := st.LifeReport(ctx, 904)
	if err != nil || r.Missing == nil || !r.Missing.TooLarge || r.Missing.Total != 4 {
		t.Fatalf("%+v %v", r.Missing, err)
	}
	if _, err := st.DB.Exec(ctx, `UPDATE sources SET life_max = 10 WHERE id = 904`); err != nil {
		t.Fatal(err)
	}
	if r, err = st.LifeReport(ctx, 904); err != nil || r.Missing.TooLarge || r.Missing.Done != 1 || r.Missing.Total != 4 {
		t.Fatalf("%+v %v", r.Missing, err)
	}
	if r, err = st.LifeReport(ctx, 905); err != nil || r.Missing.TooLarge || r.Missing.Total != 0 {
		t.Fatalf("%+v %v", r.Missing, err)
	}
}
