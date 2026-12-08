package store

import (
	"context"
	"time"
)

// GlobalAIReport summarizes AI tool adoption across all listed projects.
type GlobalAIReport struct {
	Totals  GlobalAITotals `json:"totals"`
	Tools   []GlobalAITool `json:"tools"`
	Monthly []GlobalAIMonth `json:"monthly"`
}

type GlobalAITotals struct {
	Projects int64 `json:"projects"`
	Commits  int64 `json:"commits"`
	Added    int64 `json:"added"`
}

type GlobalAITool struct {
	Tool     string    `json:"tool"`
	Projects int64     `json:"projects"`
	Commits  int64     `json:"commits"`
	Added    int64     `json:"added"`
	First    time.Time `json:"first"`
	Last     time.Time `json:"last"`
}

type GlobalAIMonth struct {
	At       time.Time `json:"at"`
	Projects int64     `json:"projects"`
	Commits  int64     `json:"commits"`
	Added    int64     `json:"added"`
}

// GlobalAI aggregates AI-credited commits, LOC, and project counts across all listed projects.
func (s *Store) GlobalAI(ctx context.Context) (*GlobalAIReport, error) {
	out := &GlobalAIReport{Tools: []GlobalAITool{}, Monthly: []GlobalAIMonth{}}

	const base = `
WITH ai_c AS (
    SELECT p.id, so.project_id, p.committed_at, p.ai_tools
      FROM churn_pairs p
      JOIN sources so ON so.id = p.source_id
      JOIN projects pr ON pr.id = so.project_id
     WHERE pr.listed
       AND p.ai_tools <> '{}'
       AND p.kind IN ('commit', 'side')
       AND NOT p.is_merge
       AND NOT p.author_bot
       AND p.status = 'done'
       AND p.committed_at IS NOT NULL
),
l AS (
    SELECT cs.pair_id, COALESCE(sum(cs.lines_added) FILTER (WHERE cs.kind <> 'docs'), 0)::bigint AS added
      FROM churn_stats cs
     WHERE cs.pair_id IN (SELECT id FROM ai_c)
     GROUP BY cs.pair_id
)`

	if err := s.DB.QueryRow(ctx, base+`
SELECT count(DISTINCT project_id)::bigint,
       count(*)::bigint,
       COALESCE(sum(l.added), 0)::bigint
  FROM ai_c LEFT JOIN l ON l.pair_id = ai_c.id`).Scan(&out.Totals.Projects, &out.Totals.Commits, &out.Totals.Added); err != nil {
		return nil, err
	}
	if out.Totals.Commits == 0 {
		return out, nil
	}

	rows, err := s.DB.Query(ctx, base+`
SELECT tool,
       count(DISTINCT ai_c.project_id)::bigint,
       count(DISTINCT ai_c.id)::bigint,
       COALESCE(sum(l.added), 0)::bigint,
       min(ai_c.committed_at),
       max(ai_c.committed_at)
  FROM ai_c
  CROSS JOIN LATERAL unnest(ai_c.ai_tools) AS tool
  LEFT JOIN l ON l.pair_id = ai_c.id
 GROUP BY tool
 ORDER BY 4 DESC, 3 DESC, tool`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var t GlobalAITool
		if err := rows.Scan(&t.Tool, &t.Projects, &t.Commits, &t.Added, &t.First, &t.Last); err != nil {
			rows.Close()
			return nil, err
		}
		out.Tools = append(out.Tools, t)
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}

	rows, err = s.DB.Query(ctx, base+`
SELECT date_trunc('month', ai_c.committed_at AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' AS m,
       count(DISTINCT ai_c.project_id)::bigint,
       count(DISTINCT ai_c.id)::bigint,
       COALESCE(sum(l.added), 0)::bigint
  FROM ai_c
  LEFT JOIN l ON l.pair_id = ai_c.id
 GROUP BY 1
 ORDER BY 1`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var m GlobalAIMonth
		if err := rows.Scan(&m.At, &m.Projects, &m.Commits, &m.Added); err != nil {
			rows.Close()
			return nil, err
		}
		out.Monthly = append(out.Monthly, m)
	}
	return out, rows.Err()
}
