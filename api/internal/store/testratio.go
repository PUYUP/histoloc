package store

import (
	"context"
	"math"
	"time"
)

// TestRatioReport compares newly added test lines against newly added src lines, per month.
type TestRatioReport struct {
	SrcAdded   int64            `json:"src_added"`
	TestsAdded int64            `json:"tests_added"`
	Ratio      *float64         `json:"ratio,omitempty"`
	Share      float64          `json:"share"`
	Buckets    []TestRatioMonth `json:"buckets"`
}

// TestRatioMonth is one UTC calendar month of added src vs test lines.
type TestRatioMonth struct {
	At         time.Time `json:"at"`
	SrcAdded   int64     `json:"src_added"`
	TestsAdded int64     `json:"tests_added"`
	Ratio      *float64  `json:"ratio,omitempty"`
	Share      float64   `json:"share"`
}

func computeRatio(tests, src int64) (*float64, float64) {
	var ratio *float64
	if src > 0 {
		v := math.Round(float64(tests)/float64(src)*10000) / 10000
		ratio = &v
	}
	var share float64
	if total := tests + src; total > 0 {
		share = math.Round(float64(tests)/float64(total)*10000) / 10000
	}
	return ratio, share
}

// TestRatio computes lines added to tests vs src per month for a project.
func (s *Store) TestRatio(ctx context.Context, project int64, series string, perCommit, myers bool) (*TestRatioReport, error) {
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}

	var q string
	if myers {
		q = `
SELECT ` + truncTo("'month'", "c.day::timestamp") + ` AT TIME ZONE 'UTC' AS b,
       COALESCE(sum(cs.added) FILTER (WHERE cs.kind = 'src'), 0)::bigint AS src_added,
       COALESCE(sum(cs.added) FILTER (WHERE cs.kind = 'tests'), 0)::bigint AS tests_added
  FROM commit_lines c
  JOIN sources so ON so.id = c.source_id
  JOIN commit_files cs ON cs.source_id = c.source_id AND cs.sha = c.sha
 WHERE c.source_id IN (` + src + `) AND so.project_id = $1
   AND ($2 = '' OR so.series = $2)
   AND cs.kind IN ('src', 'tests')
 GROUP BY 1
HAVING COALESCE(sum(cs.added) FILTER (WHERE cs.kind IN ('src', 'tests')), 0) > 0
 ORDER BY 1`
	} else {
		which := "p.kind = 'commit'"
		if perCommit {
			which = authored
		}
		q = `
SELECT ` + truncTo("'month'", "p.committed_at AT TIME ZONE 'UTC'") + ` AT TIME ZONE 'UTC' AS b,
       COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind = 'src'), 0)::bigint AS src_added,
       COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind = 'tests'), 0)::bigint AS tests_added
  FROM churn_pairs p
  JOIN sources so ON so.id = p.source_id
  JOIN churn_stats cs ON cs.pair_id = p.id
 WHERE p.source_id IN (` + src + `) AND so.project_id = $1
   AND ($2 = '' OR so.series = $2)
   AND ` + which + `
   AND p.status = 'done' AND p.committed_at IS NOT NULL
   AND cs.kind IN ('src', 'tests')
 GROUP BY 1
HAVING COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind IN ('src', 'tests')), 0) > 0
 ORDER BY 1`
	}

	rows, err := s.DB.Query(ctx, q, project, series)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := &TestRatioReport{Buckets: []TestRatioMonth{}}
	for rows.Next() {
		var m TestRatioMonth
		if err := rows.Scan(&m.At, &m.SrcAdded, &m.TestsAdded); err != nil {
			return nil, err
		}
		m.Ratio, m.Share = computeRatio(m.TestsAdded, m.SrcAdded)
		out.SrcAdded += m.SrcAdded
		out.TestsAdded += m.TestsAdded
		out.Buckets = append(out.Buckets, m)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	out.Ratio, out.Share = computeRatio(out.TestsAdded, out.SrcAdded)
	return out, nil
}
