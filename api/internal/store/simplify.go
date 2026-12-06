package store

import (
	"context"
	"time"
)

const simplifyMinReduction = 20

// SimplifyReport summarizes weeks where src code decreased while tests stayed flat or grew.
type SimplifyReport struct {
	Weeks      int64          `json:"weeks"`
	Count      int64          `json:"count"`
	SrcReduced int64          `json:"src_reduced"`
	TestsNet   int64          `json:"tests_net"`
	Recent     []SimplifyWeek `json:"recent"`
	AllWeeks   []time.Time    `json:"all_weeks"`
}

// SimplifyWeek is one Sunday-aligned UTC week of net src reduction with non-negative test delta.
type SimplifyWeek struct {
	At       time.Time `json:"at"`
	Commits  int64     `json:"commits"`
	SrcNet   int64     `json:"src_net"`
	TestsNet int64     `json:"tests_net"`
}

func isSimplifyWeek(srcNet, testsNet int64) bool {
	return srcNet <= -simplifyMinReduction && testsNet >= 0
}

// SimplifyWeeks finds weeks where net src code decreased by at least simplifyMinReduction lines
// while net test code stayed flat or increased.
func (s *Store) SimplifyWeeks(ctx context.Context, project int64, series string, perCommit, myers bool) (*SimplifyReport, error) {
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}

	var q string
	if myers {
		q = `
SELECT ` + truncTo("'week'", "c.day::timestamp") + ` AT TIME ZONE 'UTC' AS b,
       count(DISTINCT (c.source_id, c.sha))::bigint AS commits,
       COALESCE(sum(cs.added - cs.removed) FILTER (WHERE cs.kind = 'src'), 0)::bigint AS src_net,
       COALESCE(sum(cs.added - cs.removed) FILTER (WHERE cs.kind = 'tests'), 0)::bigint AS tests_net
  FROM commit_lines c
  JOIN sources so ON so.id = c.source_id
  JOIN commit_files cs ON cs.source_id = c.source_id AND cs.sha = c.sha
 WHERE c.source_id IN (` + src + `) AND so.project_id = $1
   AND ($2 = '' OR so.series = $2)
   AND cs.kind IN ('src', 'tests')
 GROUP BY 1
 ORDER BY 1`
	} else {
		which := "p.kind = 'commit'"
		if perCommit {
			which = authored
		}
		q = `
SELECT ` + truncTo("'week'", "p.committed_at AT TIME ZONE 'UTC'") + ` AT TIME ZONE 'UTC' AS b,
       count(DISTINCT p.id)::bigint AS commits,
       COALESCE(sum(cs.net_code) FILTER (WHERE cs.kind = 'src'), 0)::bigint AS src_net,
       COALESCE(sum(cs.net_code) FILTER (WHERE cs.kind = 'tests'), 0)::bigint AS tests_net
  FROM churn_pairs p
  JOIN sources so ON so.id = p.source_id
  JOIN churn_stats cs ON cs.pair_id = p.id
 WHERE p.source_id IN (` + src + `) AND so.project_id = $1
   AND ($2 = '' OR so.series = $2)
   AND ` + which + `
   AND p.status = 'done' AND p.committed_at IS NOT NULL
   AND cs.kind IN ('src', 'tests')
 GROUP BY 1
 ORDER BY 1`
	}

	rows, err := s.DB.Query(ctx, q, project, series)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := &SimplifyReport{Recent: []SimplifyWeek{}, AllWeeks: []time.Time{}}
	var matched []SimplifyWeek
	for rows.Next() {
		var w SimplifyWeek
		if err := rows.Scan(&w.At, &w.Commits, &w.SrcNet, &w.TestsNet); err != nil {
			return nil, err
		}
		out.Weeks++
		if isSimplifyWeek(w.SrcNet, w.TestsNet) {
			out.Count++
			out.SrcReduced += -w.SrcNet
			out.TestsNet += w.TestsNet
			out.AllWeeks = append(out.AllWeeks, w.At)
			matched = append(matched, w)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	// Keep up to 50 most recent simplification weeks, newest first.
	for i := len(matched) - 1; i >= 0 && len(out.Recent) < 50; i-- {
		out.Recent = append(out.Recent, matched[i])
	}
	return out, nil
}
