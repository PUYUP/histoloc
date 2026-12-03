package store

import (
	"context"
	"time"

	"github.com/jackc/pgx/v5"
)

// AIReport says how much of the work credits an AI tool. Lines are those of the commits that do,
// not lines a tool wrote: nobody records that.
type AIReport struct {
	Commits    int64         `json:"commits"` // people and AI agents, no merges, no other automation
	AICommits  int64         `json:"ai_commits"`
	First      *time.Time    `json:"first"`  // first commit crediting a tool
	Recent     AICount       `json:"recent"` // last 90 days before the newest commit
	Buckets    []AIBucket    `json:"buckets"`
	Tools      []AITool      `json:"tools"`
	Components []AIComponent `json:"components"` // since First, largest first
}

type AICount struct {
	Commits   int64 `json:"commits"`
	AICommits int64 `json:"ai_commits"`
}

type AIBucket struct {
	At        time.Time `json:"at"`
	Commits   int64     `json:"commits"`
	AICommits int64     `json:"ai_commits"`
	Added     int64     `json:"added"`
	AIAdded   int64     `json:"ai_added"`
}

type AITool struct {
	Tool    string    `json:"tool"`
	Commits int64     `json:"commits"`
	Added   int64     `json:"added"`
	First   time.Time `json:"first"`
	Last    time.Time `json:"last"`
}

type AIComponent struct {
	Component string `json:"component"`
	Added     int64  `json:"added"`
	AIAdded   int64  `json:"ai_added"`
}

func (s *Store) AIReport(ctx context.Context, project int64, bucket string, f PeopleFilter) (*AIReport, error) {
	f.Bots, f.HideAI, f.Since = false, false, nil
	var err error
	if f.src, err = s.sourceIDs(ctx, project); err != nil {
		return nil, err
	}
	r := &AIReport{Buckets: []AIBucket{}, Tools: []AITool{}, Components: []AIComponent{}}
	if err := s.DB.QueryRow(ctx, `WITH `+commitsCTE(f)+`, m AS (SELECT max(committed_at) - interval '90 days' t FROM c)
SELECT count(*), count(*) FILTER (WHERE ai_tools <> '{}'), min(committed_at) FILTER (WHERE ai_tools <> '{}'),
       count(*) FILTER (WHERE committed_at > m.t), count(*) FILTER (WHERE committed_at > m.t AND ai_tools <> '{}')
  FROM c CROSS JOIN m`, project, nil, f.Series, f.Bots).Scan(&r.Commits, &r.AICommits, &r.First, &r.Recent.Commits, &r.Recent.AICommits); err != nil {
		return nil, err
	}
	if r.AICommits == 0 {
		return r, nil // the common case stays cheap
	}
	lines := `,
l AS (SELECT cs.pair_id, sum(cs.lines_added)::bigint a FROM ` + statsTable(f) + ` cs
       WHERE cs.pair_id IN (SELECT id FROM c) AND ` + kindCase + ` = ANY($5) GROUP BY 1)`

	rows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+lines+`
SELECT `+truncTo("$6", "c.committed_at AT TIME ZONE 'UTC'")+` AT TIME ZONE 'UTC', count(*), count(*) FILTER (WHERE ai_tools <> '{}'),
       COALESCE(sum(l.a), 0)::bigint, COALESCE(sum(l.a) FILTER (WHERE ai_tools <> '{}'), 0)::bigint
  FROM c LEFT JOIN l ON l.pair_id = c.id GROUP BY 1 ORDER BY 1`, project, nil, f.Series, f.Bots, f.Kinds, bucket)
	if err != nil {
		return nil, err
	}
	if r.Buckets, err = pgx.CollectRows(rows, pgx.RowToStructByPos[AIBucket]); err != nil {
		return nil, err
	}

	rows, err = s.DB.Query(ctx, `WITH `+commitsCTE(f)+lines+`
SELECT tool, count(*), COALESCE(sum(l.a), 0)::bigint, min(c.committed_at), max(c.committed_at)
  FROM c CROSS JOIN LATERAL unnest(c.ai_tools) tool LEFT JOIN l ON l.pair_id = c.id GROUP BY 1 ORDER BY 2 DESC, 1`,
		project, nil, f.Series, f.Bots, f.Kinds)
	if err != nil {
		return nil, err
	}
	if r.Tools, err = pgx.CollectRows(rows, pgx.RowToStructByPos[AITool]); err != nil {
		return nil, err
	}

	rows, err = s.DB.Query(ctx, `WITH `+commitsCTE(f)+`
SELECT cs.component, sum(cs.lines_added)::bigint, COALESCE(sum(cs.lines_added) FILTER (WHERE c.ai_tools <> '{}'), 0)::bigint
  FROM c JOIN `+statsTable(f)+` cs ON cs.pair_id = c.id
 WHERE c.committed_at >= $6 AND `+kindCase+` = ANY($5)
 GROUP BY 1 HAVING sum(cs.lines_added) > 0 ORDER BY 2 DESC LIMIT 12`, project, nil, f.Series, f.Bots, f.Kinds, r.First)
	if err != nil {
		return nil, err
	}
	r.Components, err = pgx.CollectRows(rows, pgx.RowToStructByPos[AIComponent])
	return r, err
}
