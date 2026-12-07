package store

import (
	"context"
	"time"
)

// OrgReport aggregates all listed projects under an owner/organization slug prefix (e.g. "github.com/laravel").
type OrgReport struct {
	Org      string       `json:"org"`
	Totals   OrgTotals    `json:"totals"`
	Projects []OrgProject `json:"projects"`
}

type OrgTotals struct {
	Projects   int64   `json:"projects"`
	Files      int64   `json:"files"`
	Code       int64   `json:"code"`
	Tests      int64   `json:"tests"`
	TestShare  float64 `json:"test_share"`
	Commits30d int64   `json:"commits_30d"`
	Net30d     int64   `json:"net_30d"`
}

type OrgProject struct {
	ID          int64      `json:"id"`
	Slug        string     `json:"slug"`
	Name        string     `json:"name"`
	Description string     `json:"description"`
	Files       int64      `json:"files"`
	Code        int64      `json:"code"`
	Tests       int64      `json:"tests"`
	TestShare   float64    `json:"test_share"`
	Commits30d  int64      `json:"commits_30d"`
	Net30d      int64      `json:"net_30d"`
	LatestAt    *time.Time `json:"latest_at"`
}

// OrgPortfolio returns aggregate and per-project health metrics for all listed projects under prefix.
func (s *Store) OrgPortfolio(ctx context.Context, prefix string) (*OrgReport, error) {
	rows, err := s.DB.Query(ctx, latestCTE+`,
recent AS (
    SELECT so.project_id,
           count(DISTINCT p.id)::bigint AS commits_30d,
           COALESCE(sum(cs.net_code), 0)::bigint AS net_30d
      FROM sources so
      JOIN churn_pairs p ON p.source_id = so.id
      LEFT JOIN churn_stats cs ON cs.pair_id = p.id
     WHERE p.kind = 'commit' AND p.status = 'done'
       AND p.committed_at >= now() - interval '30 days'
     GROUP BY so.project_id
)
SELECT p.id, p.slug, p.name, p.description,
       (SELECT max(l.committed_at) FROM latest l WHERE l.project_id = p.id),
       COALESCE(sum(st.files), 0)::bigint,
       COALESCE(sum(st.code), 0)::bigint,
       COALESCE(sum(st.code) FILTER (WHERE st.kind = 'src'), 0)::bigint,
       COALESCE(sum(st.code) FILTER (WHERE st.kind = 'tests'), 0)::bigint,
       COALESCE(r.commits_30d, 0)::bigint,
       COALESCE(r.net_30d, 0)::bigint
  FROM projects p
  LEFT JOIN latest l ON l.project_id = p.id
  LEFT JOIN snapshot_stats st ON st.snapshot_id = l.id
  LEFT JOIN recent r ON r.project_id = p.id
 WHERE p.listed AND (lower(p.slug) LIKE lower($1) || '/%' OR lower(p.slug) = lower($1))
 GROUP BY p.id, r.commits_30d, r.net_30d
 ORDER BY COALESCE(sum(st.code), 0) DESC, p.name`, prefix)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := &OrgReport{Org: prefix, Projects: []OrgProject{}}
	var totalSrc int64
	for rows.Next() {
		var pr OrgProject
		var src int64
		if err := rows.Scan(&pr.ID, &pr.Slug, &pr.Name, &pr.Description, &pr.LatestAt,
			&pr.Files, &pr.Code, &src, &pr.Tests, &pr.Commits30d, &pr.Net30d); err != nil {
			return nil, err
		}
		if src+pr.Tests > 0 {
			pr.TestShare = float64(pr.Tests) / float64(src+pr.Tests)
		}
		out.Totals.Projects++
		out.Totals.Files += pr.Files
		out.Totals.Code += pr.Code
		out.Totals.Tests += pr.Tests
		out.Totals.Commits30d += pr.Commits30d
		out.Totals.Net30d += pr.Net30d
		totalSrc += src
		out.Projects = append(out.Projects, pr)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if totalSrc+out.Totals.Tests > 0 {
		out.Totals.TestShare = float64(out.Totals.Tests) / float64(totalSrc+out.Totals.Tests)
	}
	return out, nil
}

// OrgSummary is one organization/owner row for the /org directory.
type OrgSummary struct {
	Org        string  `json:"org"`
	Projects   int64   `json:"projects"`
	Code       int64   `json:"code"`
	Tests      int64   `json:"tests"`
	TestShare  float64 `json:"test_share"`
	Commits30d int64   `json:"commits_30d"`
	Net30d     int64   `json:"net_30d"`
}

// ListOrgs groups all listed projects by their owner/organization prefix.
func (s *Store) ListOrgs(ctx context.Context) ([]OrgSummary, error) {
	rows, err := s.DB.Query(ctx, latestCTE+`,
recent AS (
    SELECT so.project_id,
           count(DISTINCT p.id)::bigint AS commits_30d,
           COALESCE(sum(cs.net_code), 0)::bigint AS net_30d
      FROM sources so
      JOIN churn_pairs p ON p.source_id = so.id
      LEFT JOIN churn_stats cs ON cs.pair_id = p.id
     WHERE p.kind = 'commit' AND p.status = 'done'
       AND p.committed_at >= now() - interval '30 days'
     GROUP BY so.project_id
),
per_proj AS (
    SELECT p.id,
           CASE WHEN position('/' in p.slug) > 0 THEN regexp_replace(lower(p.slug), '/[^/]+$', '') ELSE lower(p.slug) END AS org,
           COALESCE(sum(st.code), 0)::bigint AS code,
           COALESCE(sum(st.code) FILTER (WHERE st.kind = 'src'), 0)::bigint AS src,
           COALESCE(sum(st.code) FILTER (WHERE st.kind = 'tests'), 0)::bigint AS tests,
           COALESCE(r.commits_30d, 0)::bigint AS commits_30d,
           COALESCE(r.net_30d, 0)::bigint AS net_30d
      FROM projects p
      LEFT JOIN latest l ON l.project_id = p.id
      LEFT JOIN snapshot_stats st ON st.snapshot_id = l.id
      LEFT JOIN recent r ON r.project_id = p.id
     WHERE p.listed
     GROUP BY p.id, p.slug, r.commits_30d, r.net_30d
)
SELECT org,
       count(*)::bigint,
       COALESCE(sum(code), 0)::bigint,
       COALESCE(sum(src), 0)::bigint,
       COALESCE(sum(tests), 0)::bigint,
       COALESCE(sum(commits_30d), 0)::bigint,
       COALESCE(sum(net_30d), 0)::bigint
  FROM per_proj
 GROUP BY org
 ORDER BY count(*) DESC, sum(code) DESC, org`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := []OrgSummary{}
	for rows.Next() {
		var o OrgSummary
		var src int64
		if err := rows.Scan(&o.Org, &o.Projects, &o.Code, &src, &o.Tests, &o.Commits30d, &o.Net30d); err != nil {
			return nil, err
		}
		if src+o.Tests > 0 {
			o.TestShare = float64(o.Tests) / float64(src+o.Tests)
		}
		out = append(out, o)
	}
	return out, rows.Err()
}
