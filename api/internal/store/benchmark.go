package store

import (
	"context"
	"math"
	"sort"
)

// BenchmarkReport compares a project against all listed public projects in histoloc.
type BenchmarkReport struct {
	TotalProjects int              `json:"total_projects"`
	Code          *BenchmarkMetric `json:"code,omitempty"`
	TestShare     *BenchmarkMetric `json:"test_share,omitempty"`
	CommitMedian  *BenchmarkMetric `json:"commit_median,omitempty"`
	TestNewRatio  *BenchmarkMetric `json:"test_new_ratio,omitempty"`
}

type BenchmarkMetric struct {
	Value      float64 `json:"value"`
	Median     float64 `json:"median"`
	P25        float64 `json:"p25"`
	P75        float64 `json:"p75"`
	Percentile int     `json:"percentile"` // 0..100 (% of peers at or below Value)
	Peers      int     `json:"peers"`
}

func summarizeMetric(val float64, peers []float64) *BenchmarkMetric {
	if len(peers) < 2 {
		return nil
	}
	s := append([]float64(nil), peers...)
	sort.Float64s(s)
	pctAt := func(p float64) float64 {
		idx := p * float64(len(s)-1)
		lo := int(math.Floor(idx))
		hi := int(math.Ceil(idx))
		if lo == hi {
			return s[lo]
		}
		return s[lo] + (idx-float64(lo))*(s[hi]-s[lo])
	}
	le := 0
	for _, v := range s {
		if v <= val {
			le++
		}
	}
	return &BenchmarkMetric{
		Value:      val,
		Median:     pctAt(0.5),
		P25:        pctAt(0.25),
		P75:        pctAt(0.75),
		Percentile: int(math.Round(100 * float64(le) / float64(len(s)))),
		Peers:      len(s),
	}
}

// Benchmark compares a single project against all listed projects on size, test share,
// recent 30d median commit size, and recent 30d test-to-code ratio.
func (s *Store) Benchmark(ctx context.Context, project int64) (*BenchmarkReport, error) {
	rows, err := s.DB.Query(ctx, latestCTE+`
SELECT p.id,
       COALESCE(sum(st.code), 0)::float8 AS code,
       COALESCE(sum(st.code) FILTER (WHERE st.kind = 'src'), 0)::float8 AS src_code,
       COALESCE(sum(st.code) FILTER (WHERE st.kind = 'tests'), 0)::float8 AS test_code
  FROM projects p
  JOIN latest l ON l.project_id = p.id
  JOIN snapshot_stats st ON st.snapshot_id = l.id
 WHERE p.listed OR p.id = $1
 GROUP BY p.id`, project)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var codes, shares []float64
	var myCode, myShare float64
	var hasMe, hasMyShare bool
	listedCount := 0
	for rows.Next() {
		var id int64
		var code, src, tests float64
		if err := rows.Scan(&id, &code, &src, &tests); err != nil {
			return nil, err
		}
		if code <= 0 {
			continue
		}
		if id == project {
			myCode = code
			hasMe = true
			if src+tests > 0 {
				myShare = tests / (src + tests)
				hasMyShare = true
			}
		} else {
			listedCount++
			codes = append(codes, code)
			if src+tests >= 1000 {
				shares = append(shares, tests/(src+tests))
			}
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}

	out := &BenchmarkReport{TotalProjects: listedCount}
	if hasMe {
		out.Code = summarizeMetric(myCode, codes)
	}
	if hasMyShare {
		out.TestShare = summarizeMetric(myShare, shares)
	}

	// Recent 30-day commit median size & test-to-code ratio across listed projects.
	rows2, err := s.DB.Query(ctx, `
WITH pc AS (
    SELECT so.project_id, p.id AS pair_id,
           COALESCE(sum(cs.lines_added + cs.lines_removed) FILTER (WHERE cs.kind IN ('src', 'tests')), 0)::bigint AS sz,
           COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind = 'src'), 0)::bigint AS src_added,
           COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind = 'tests'), 0)::bigint AS test_added
      FROM churn_pairs p
      JOIN sources so ON so.id = p.source_id
      JOIN projects pr ON pr.id = so.project_id
      JOIN churn_stats cs ON cs.pair_id = p.id
     WHERE (pr.listed OR pr.id = $1)
       AND p.kind = 'commit' AND p.status = 'done'
       AND p.committed_at >= now() - interval '30 days'
     GROUP BY so.project_id, p.id
)
SELECT project_id,
       count(*) FILTER (WHERE sz > 0)::bigint,
       COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY sz) FILTER (WHERE sz > 0), 0)::float8,
       COALESCE(sum(src_added), 0)::float8,
       COALESCE(sum(test_added), 0)::float8
  FROM pc
 GROUP BY project_id`, project)
	if err != nil {
		return nil, err
	}
	defer rows2.Close()

	var medians, ratios []float64
	var myMedian, myRatio float64
	var hasMyMedian, hasMyRatio bool
	for rows2.Next() {
		var id, nCommits int64
		var med, srcAdd, testAdd float64
		if err := rows2.Scan(&id, &nCommits, &med, &srcAdd, &testAdd); err != nil {
			return nil, err
		}
		if id == project {
			if nCommits >= 5 {
				myMedian = med
				hasMyMedian = true
			}
			if srcAdd > 0 {
				myRatio = testAdd / srcAdd
				hasMyRatio = true
			}
		} else {
			if nCommits >= 5 {
				medians = append(medians, med)
			}
			if srcAdd >= 100 {
				ratios = append(ratios, testAdd/srcAdd)
			}
		}
	}
	if err := rows2.Err(); err != nil {
		return nil, err
	}
	if hasMyMedian {
		out.CommitMedian = summarizeMetric(myMedian, medians)
	}
	if hasMyRatio {
		out.TestNewRatio = summarizeMetric(myRatio, ratios)
	}
	return out, nil
}
