package store

import (
	"context"
	"math"
	"time"
)

// TestRatioReport compares newly added test lines against newly added src lines, per month.
type TestRatioReport struct {
	SrcAdded   int64             `json:"src_added"`
	TestsAdded int64             `json:"tests_added"`
	Ratio      *float64          `json:"ratio,omitempty"`
	Share      float64           `json:"share"`
	Buckets    []TestRatioMonth  `json:"buckets"`
	AI         *TestRatioCompare `json:"ai,omitempty"`
}

// TestRatioCompare compares test-to-code additions of AI-credited commits vs other non-merge,
// non-bot commits since the first commit that credits an AI tool.
type TestRatioCompare struct {
	Since  time.Time      `json:"since"`
	With   TestRatioGroup `json:"with"`
	Others TestRatioGroup `json:"others"`
}

type TestRatioGroup struct {
	Commits    int64    `json:"commits"`
	SrcAdded   int64    `json:"src_added"`
	TestsAdded int64    `json:"tests_added"`
	Ratio      *float64 `json:"ratio,omitempty"`
	Share      float64  `json:"share"`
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
	if !myers {
		out.AI, err = s.testRatioAI(ctx, project, src, series)
		if err != nil {
			return nil, err
		}
	}
	return out, nil
}

func (s *Store) testRatioAI(ctx context.Context, project int64, src, series string) (*TestRatioCompare, error) {
	rows, err := s.DB.Query(ctx, `
WITH pc AS (
    SELECT p.committed_at,
           (p.ai_tools <> '{}') AS is_ai,
           COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind = 'src'), 0)::bigint AS src_added,
           COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind = 'tests'), 0)::bigint AS tests_added
      FROM churn_pairs p
      JOIN sources so ON so.id = p.source_id
      JOIN churn_stats cs ON cs.pair_id = p.id
     WHERE p.source_id IN (`+src+`) AND so.project_id = $1
       AND ($2 = '' OR so.series = $2)
       AND p.kind IN ('commit', 'side') AND NOT p.is_merge AND NOT p.author_bot
       AND p.status = 'done' AND p.committed_at IS NOT NULL
       AND cs.kind IN ('src', 'tests')
     GROUP BY p.id, p.committed_at, p.ai_tools
    HAVING COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind IN ('src', 'tests')), 0) > 0
),
since AS (
    SELECT min(committed_at) AS t FROM pc WHERE is_ai
)
SELECT s.t, pc.is_ai,
       count(*)::bigint,
       COALESCE(sum(pc.src_added), 0)::bigint,
       COALESCE(sum(pc.tests_added), 0)::bigint
  FROM pc CROSS JOIN since s
 WHERE s.t IS NOT NULL AND pc.committed_at >= s.t
 GROUP BY s.t, pc.is_ai`, project, series)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var cmp TestRatioCompare
	var hasAI, hasOthers bool
	for rows.Next() {
		var isAI bool
		var g TestRatioGroup
		if err := rows.Scan(&cmp.Since, &isAI, &g.Commits, &g.SrcAdded, &g.TestsAdded); err != nil {
			return nil, err
		}
		g.Ratio, g.Share = computeRatio(g.TestsAdded, g.SrcAdded)
		if isAI {
			cmp.With = g
			hasAI = true
		} else {
			cmp.Others = g
			hasOthers = true
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if !hasAI || !hasOthers || cmp.With.Commits < lifeMinCommits || cmp.Others.Commits < lifeMinCommits {
		return nil, nil
	}
	return &cmp, nil
}
