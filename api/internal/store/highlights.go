package store

import (
	"context"
	"time"
)

// HomeHighlights holds summary leaderboards shown on the home page (project-level only).
type HomeHighlights struct {
	UpdatedAt time.Time       `json:"updated_at"`
	Growing   []HighlightItem `json:"growing"`
	Active    []HighlightItem `json:"active"`
	Tested    []HighlightItem `json:"tested"`
	AI        []HighlightItem `json:"ai"`
}

// HighlightItem is one project row inside a home page card.
type HighlightItem struct {
	ID      int64   `json:"id"`
	Slug    string  `json:"slug"`
	Name    string  `json:"name"`
	Value   float64 `json:"value"`   // primary metric (net LOC, commits, test share, or AI share)
	Commits int64   `json:"commits"` // secondary count where relevant
	Extra   int64   `json:"extra"`   // secondary lines/total count
}

// Highlights computes project-level highlight cards for the home page.
func (s *Store) Highlights(ctx context.Context) (*HomeHighlights, error) {
	out := &HomeHighlights{
		UpdatedAt: time.Now().UTC(),
		Growing:   []HighlightItem{},
		Active:    []HighlightItem{},
		Tested:    []HighlightItem{},
		AI:        []HighlightItem{},
	}

	// 1 & 2: Last 7 days growth (net LOC) and activity (commits) from churn_pairs + churn_stats.
	rows, err := s.DB.Query(ctx, `
WITH recent AS (
    SELECT so.project_id, p.id AS pair_id
      FROM sources so
      JOIN projects pr ON pr.id = so.project_id
      JOIN churn_pairs p ON p.source_id = so.id
     WHERE pr.listed
       AND p.kind = 'commit'
       AND p.status = 'done'
       AND p.committed_at >= now() - interval '7 days'
),
agg AS (
    SELECT r.project_id,
           count(DISTINCT r.pair_id)::bigint AS commits,
           COALESCE(sum(cs.net_code), 0)::bigint AS net_code,
           COALESCE(sum(cs.lines_added), 0)::bigint AS added
      FROM recent r
      LEFT JOIN churn_stats cs ON cs.pair_id = r.pair_id
     GROUP BY r.project_id
)
SELECT p.id, p.slug, p.name, a.net_code::float8, a.commits, a.added
  FROM agg a
  JOIN projects p ON p.id = a.project_id
 WHERE a.net_code > 0
 ORDER BY a.net_code DESC, a.commits DESC
 LIMIT 5`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var it HighlightItem
		if err := rows.Scan(&it.ID, &it.Slug, &it.Name, &it.Value, &it.Commits, &it.Extra); err != nil {
			rows.Close()
			return nil, err
		}
		out.Growing = append(out.Growing, it)
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}

	rows, err = s.DB.Query(ctx, `
WITH recent AS (
    SELECT so.project_id, p.id AS pair_id
      FROM sources so
      JOIN projects pr ON pr.id = so.project_id
      JOIN churn_pairs p ON p.source_id = so.id
     WHERE pr.listed
       AND p.kind = 'commit'
       AND p.status = 'done'
       AND p.committed_at >= now() - interval '7 days'
),
agg AS (
    SELECT r.project_id,
           count(DISTINCT r.pair_id)::bigint AS commits,
           COALESCE(sum(cs.net_code), 0)::bigint AS net_code
      FROM recent r
      LEFT JOIN churn_stats cs ON cs.pair_id = r.pair_id
     GROUP BY r.project_id
)
SELECT p.id, p.slug, p.name, a.commits::float8, a.commits, a.net_code
  FROM agg a
  JOIN projects p ON p.id = a.project_id
 ORDER BY a.commits DESC, a.net_code DESC
 LIMIT 5`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var it HighlightItem
		if err := rows.Scan(&it.ID, &it.Slug, &it.Name, &it.Value, &it.Commits, &it.Extra); err != nil {
			rows.Close()
			return nil, err
		}
		out.Active = append(out.Active, it)
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}

	// 3: Highest share of test code among latest snapshots.
	rows, err = s.DB.Query(ctx, latestCTE+`
SELECT p.id, p.slug, p.name,
       (sum(st.code) FILTER (WHERE st.kind = 'tests'))::float8 / NULLIF(sum(st.code) FILTER (WHERE st.kind IN ('src', 'tests')), 0)::float8 AS share,
       COALESCE(sum(st.code) FILTER (WHERE st.kind = 'tests'), 0)::bigint AS tests,
       COALESCE(sum(st.code) FILTER (WHERE st.kind = 'src'), 0)::bigint AS src
  FROM projects p
  JOIN latest l ON l.project_id = p.id
  JOIN snapshot_stats st ON st.snapshot_id = l.id
 WHERE p.listed AND st.kind IN ('src', 'tests')
 GROUP BY p.id, p.slug, p.name
HAVING COALESCE(sum(st.code) FILTER (WHERE st.kind IN ('src', 'tests')), 0) >= 1000
   AND COALESCE(sum(st.code) FILTER (WHERE st.kind = 'tests'), 0) > 0
 ORDER BY share DESC, tests DESC
 LIMIT 5`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var it HighlightItem
		if err := rows.Scan(&it.ID, &it.Slug, &it.Name, &it.Value, &it.Commits, &it.Extra); err != nil {
			rows.Close()
			return nil, err
		}
		out.Tested = append(out.Tested, it)
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}

	// 4: Highest share of AI-credited commits in the last 30 days.
	rows, err = s.DB.Query(ctx, `
SELECT p.id, p.slug, p.name,
       (count(*) FILTER (WHERE cp.ai_tools <> '{}'))::float8 / count(*)::float8 AS share,
       (count(*) FILTER (WHERE cp.ai_tools <> '{}'))::bigint AS ai_commits,
       count(*)::bigint AS total_commits
  FROM sources so
  JOIN projects p ON p.id = so.project_id
  JOIN churn_pairs cp ON cp.source_id = so.id
 WHERE p.listed
   AND cp.kind IN ('commit', 'side')
   AND NOT cp.is_merge
   AND NOT cp.author_bot
   AND cp.status = 'done'
   AND cp.committed_at >= now() - interval '30 days'
 GROUP BY p.id, p.slug, p.name
HAVING count(*) >= 5
   AND count(*) FILTER (WHERE cp.ai_tools <> '{}') > 0
 ORDER BY share DESC, ai_commits DESC
 LIMIT 5`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var it HighlightItem
		if err := rows.Scan(&it.ID, &it.Slug, &it.Name, &it.Value, &it.Commits, &it.Extra); err != nil {
			rows.Close()
			return nil, err
		}
		out.AI = append(out.AI, it)
	}
	return out, rows.Err()
}
