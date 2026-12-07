package store

import (
	"context"
	"math"
	"time"

	"github.com/jackc/pgx/v5"
)

const giantCommitLines = 1000

// SizeReport summarizes commit size distribution (added + removed lines) for a project.
type SizeReport struct {
	Commits    int64        `json:"commits"`
	Median     float64      `json:"median"`
	P90        float64      `json:"p90"`
	GiantCount int64        `json:"giant_count"`
	GiantShare float64      `json:"giant_share"`
	Buckets    []SizeBucket `json:"buckets"`
	AI         *SizeCompare `json:"ai,omitempty"`
}

// SizeCompare compares commit sizes of AI-credited commits vs other non-merge, non-bot commits
// since the first commit that credits an AI tool.
type SizeCompare struct {
	Since  time.Time `json:"since"`
	With   SizeGroup `json:"with"`
	Others SizeGroup `json:"others"`
}

type SizeGroup struct {
	Commits    int64   `json:"commits"`
	Median     float64 `json:"median"`
	P90        float64 `json:"p90"`
	GiantCount int64   `json:"giant_count"`
	GiantShare float64 `json:"giant_share"`
}

// SizeBucket is the commit size distribution for one calendar period.
type SizeBucket struct {
	At         time.Time `json:"at"`
	Commits    int64     `json:"commits"`
	Median     float64   `json:"median"`
	P90        float64   `json:"p90"`
	GiantCount int64     `json:"giant_count"`
	GiantShare float64   `json:"giant_share"`
}

func giantShare(giant, commits int64) float64 {
	if commits <= 0 {
		return 0
	}
	return math.Round(float64(giant)/float64(commits)*10000) / 10000
}

// CommitSizes computes median, 90th percentile, and share of commits > 1,000 lines,
// overall and per calendar bucket, matching the project's Changes filters.
func (s *Store) CommitSizes(ctx context.Context, project int64, bucket, series string, kinds []string, perCommit, myers bool) (*SizeReport, error) {
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}

	var perCommitCTE string
	if myers {
		perCommitCTE = `
SELECT c.day::timestamp AS at, sum(cs.added + cs.removed)::bigint AS sz
  FROM commit_lines c
  JOIN sources so ON so.id = c.source_id
  JOIN commit_files cs ON cs.source_id = c.source_id AND cs.sha = c.sha
 WHERE c.source_id IN (` + src + `) AND so.project_id = $1
   AND ($2 = '' OR so.series = $2)
   AND ` + kindCase + ` = ANY($3)
 GROUP BY c.source_id, c.sha, c.day
HAVING sum(cs.added + cs.removed) > 0`
	} else {
		which := "p.kind = 'commit'"
		if perCommit {
			which = authored
		}
		perCommitCTE = `
SELECT (p.committed_at AT TIME ZONE 'UTC') AS at, sum(cs.lines_added + cs.lines_removed)::bigint AS sz
  FROM churn_pairs p
  JOIN sources so ON so.id = p.source_id
  JOIN churn_stats cs ON cs.pair_id = p.id
  CROSS JOIN LATERAL (SELECT CASE WHEN cs.kind IN ('src', 'tests', 'vendor', 'docs') THEN cs.kind ELSE 'other' END k) kk
 WHERE p.source_id IN (` + src + `) AND so.project_id = $1
   AND ($2 = '' OR so.series = $2)
   AND ` + which + `
   AND p.status = 'done' AND p.committed_at IS NOT NULL
   AND kk.k = ANY($3)
 GROUP BY p.id, p.committed_at
HAVING sum(cs.lines_added + cs.lines_removed) > 0`
	}

	out := &SizeReport{Buckets: []SizeBucket{}}
	err = s.DB.QueryRow(ctx, `WITH pc AS (`+perCommitCTE+`)
SELECT count(*)::bigint,
       COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY sz), 0)::float8,
       COALESCE(percentile_cont(0.9) WITHIN GROUP (ORDER BY sz), 0)::float8,
       count(*) FILTER (WHERE sz > $4)::bigint
  FROM pc`, project, series, kinds, giantCommitLines).Scan(&out.Commits, &out.Median, &out.P90, &out.GiantCount)
	if err != nil {
		return nil, err
	}
	out.GiantShare = giantShare(out.GiantCount, out.Commits)
	if out.Commits == 0 {
		return out, nil
	}

	rows, err := s.DB.Query(ctx, `WITH pc AS (`+perCommitCTE+`)
SELECT `+truncTo("$4", "at")+` AT TIME ZONE 'UTC' AS b,
       count(*)::bigint,
       percentile_cont(0.5) WITHIN GROUP (ORDER BY sz)::float8,
       percentile_cont(0.9) WITHIN GROUP (ORDER BY sz)::float8,
       count(*) FILTER (WHERE sz > $5)::bigint
  FROM pc
 GROUP BY 1
 ORDER BY 1`, project, series, kinds, bucket, giantCommitLines)
	if err != nil {
		return nil, err
	}
	out.Buckets, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (SizeBucket, error) {
		var b SizeBucket
		if err := r.Scan(&b.At, &b.Commits, &b.Median, &b.P90, &b.GiantCount); err != nil {
			return b, err
		}
		b.GiantShare = giantShare(b.GiantCount, b.Commits)
		return b, nil
	})
	if err != nil {
		return nil, err
	}
	if !myers {
		out.AI, err = s.commitSizeAI(ctx, project, src, series, kinds)
		if err != nil {
			return nil, err
		}
	}
	return out, nil
}

func (s *Store) commitSizeAI(ctx context.Context, project int64, src, series string, kinds []string) (*SizeCompare, error) {
	rows, err := s.DB.Query(ctx, `
WITH pc AS (
    SELECT p.committed_at,
           (p.ai_tools <> '{}') AS is_ai,
           sum(cs.lines_added + cs.lines_removed)::bigint AS sz
      FROM churn_pairs p
      JOIN sources so ON so.id = p.source_id
      JOIN churn_stats cs ON cs.pair_id = p.id
      CROSS JOIN LATERAL (SELECT CASE WHEN cs.kind IN ('src', 'tests', 'vendor', 'docs') THEN cs.kind ELSE 'other' END k) kk
     WHERE p.source_id IN (`+src+`) AND so.project_id = $1
       AND ($2 = '' OR so.series = $2)
       AND p.kind IN ('commit', 'side') AND NOT p.is_merge AND NOT p.author_bot
       AND p.status = 'done' AND p.committed_at IS NOT NULL
       AND kk.k = ANY($3)
     GROUP BY p.id, p.committed_at, p.ai_tools
    HAVING sum(cs.lines_added + cs.lines_removed) > 0
),
since AS (
    SELECT min(committed_at) AS t FROM pc WHERE is_ai
)
SELECT s.t, pc.is_ai,
       count(*)::bigint,
       percentile_cont(0.5) WITHIN GROUP (ORDER BY pc.sz)::float8,
       percentile_cont(0.9) WITHIN GROUP (ORDER BY pc.sz)::float8,
       count(*) FILTER (WHERE pc.sz > $4)::bigint
  FROM pc CROSS JOIN since s
 WHERE s.t IS NOT NULL AND pc.committed_at >= s.t
 GROUP BY s.t, pc.is_ai`, project, series, kinds, giantCommitLines)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var cmp SizeCompare
	var hasAI, hasOthers bool
	for rows.Next() {
		var isAI bool
		var g SizeGroup
		if err := rows.Scan(&cmp.Since, &isAI, &g.Commits, &g.Median, &g.P90, &g.GiantCount); err != nil {
			return nil, err
		}
		g.GiantShare = giantShare(g.GiantCount, g.Commits)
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
