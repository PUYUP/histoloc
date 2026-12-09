package store

import (
	"context"
	"sort"
	"time"
)

// IndexReport is a TIOBE-style weekly ranking of listed projects by net code (added - deleted) in their commits.
type IndexReport struct {
	UpdatedAt time.Time   `json:"updated_at"`
	Items     []IndexItem `json:"items"`
}

// IndexItem is one project's position in the weekly LOC index.
type IndexItem struct {
	ID          int64   `json:"id"`
	Slug        string  `json:"slug"`
	Name        string  `json:"name"`
	Rank        int     `json:"rank"`
	PrevRank    int     `json:"prev_rank"`
	Change      int     `json:"change"`  // prev_rank - rank (+ = moved up, - = moved down)
	Added       int64   `json:"added"`   // code lines added by this week's commits (no comments, blank lines, text or docs)
	Deleted     int64   `json:"deleted"` // code lines deleted by this week's commits
	Gain        int64   `json:"gain"`    // net = added - deleted
	PrevAdded   int64   `json:"prev_added"`
	PrevDeleted int64   `json:"prev_deleted"`
	PrevGain    int64   `json:"prev_gain"`
	Pending     bool    `json:"pending"` // some commits of these two weeks are not counted yet
	Code        int64   `json:"code"`    // current LOC (without comments & docs)
	Share       float64 `json:"share"`   // share of positive weekly net across listed projects
}

// WeeklyIndex ranks all listed projects by net code lines (added - deleted) of the first-parent commits
// made in the last 7 days, and in the 7 days before for the previous rank. Commits rather than two
// snapshots keep it fair: a snapshot recounted with newer readers, or a sparse sample, is not growth.
func (s *Store) WeeklyIndex(ctx context.Context) (*IndexReport, error) {
	rows, err := s.DB.Query(ctx, latestCTE+`,
active_src AS (
    SELECT so.id, so.project_id
      FROM sources so
     WHERE so.include_head
        OR NOT EXISTS (SELECT 1 FROM sources s2 WHERE s2.project_id = so.project_id AND s2.include_head)
),
pairs AS (
    SELECT a.project_id, cp.id, cp.status, cp.committed_at > now() - interval '7 days' AS this_week
      FROM active_src a
      JOIN churn_pairs cp ON cp.source_id = a.id
     WHERE cp.kind = 'commit' AND cp.committed_at > now() - interval '14 days' AND cp.committed_at <= now()
),
w AS (
    SELECT pr.project_id,
           COALESCE(sum(cs.code_added) FILTER (WHERE pr.this_week), 0)::bigint AS a0,
           COALESCE(sum(cs.code_removed) FILTER (WHERE pr.this_week), 0)::bigint AS d0,
           COALESCE(sum(cs.code_added) FILTER (WHERE NOT pr.this_week), 0)::bigint AS a1,
           COALESCE(sum(cs.code_removed) FILTER (WHERE NOT pr.this_week), 0)::bigint AS d1
      FROM pairs pr
      CROSS JOIN LATERAL (SELECT sum(code_added) AS code_added, sum(code_removed) AS code_removed
                            FROM churn_stats WHERE pair_id = pr.id AND kind <> 'docs') cs
     WHERE pr.status = 'done'
     GROUP BY pr.project_id
),
pend AS (SELECT DISTINCT project_id FROM pairs WHERE status <> 'done'),
c0 AS (
    SELECT l.project_id, COALESCE(sum(st.code) FILTER (WHERE st.kind <> 'docs'), 0)::bigint AS code
      FROM latest l JOIN snapshot_stats st ON st.snapshot_id = l.id
     GROUP BY l.project_id
)
SELECT p.id, p.slug, p.name,
       COALESCE(c0.code, 0)::bigint,
       COALESCE(w.a0, 0), COALESCE(w.d0, 0), COALESCE(w.a1, 0), COALESCE(w.d1, 0),
       pend.project_id IS NOT NULL
  FROM projects p
  LEFT JOIN c0 ON c0.project_id = p.id
  LEFT JOIN w ON w.project_id = p.id
  LEFT JOIN pend ON pend.project_id = p.id
 WHERE p.listed`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var list []IndexItem
	var totalPos int64
	for rows.Next() {
		var it IndexItem
		if err := rows.Scan(&it.ID, &it.Slug, &it.Name, &it.Code,
			&it.Added, &it.Deleted, &it.PrevAdded, &it.PrevDeleted, &it.Pending); err != nil {
			return nil, err
		}
		it.Gain = it.Added - it.Deleted
		it.PrevGain = it.PrevAdded - it.PrevDeleted
		if it.Gain > 0 {
			totalPos += it.Gain
		}
		list = append(list, it)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}

	rank := func(net func(*IndexItem) int64) {
		sort.Slice(list, func(i, j int) bool {
			a, b := &list[i], &list[j]
			if net(a) != net(b) {
				return net(a) > net(b)
			}
			if a.Code != b.Code {
				return a.Code > b.Code
			}
			return a.Name < b.Name
		})
	}
	// The previous week's rank first, then this week's.
	rank(func(it *IndexItem) int64 { return it.PrevGain })
	for i := range list {
		list[i].PrevRank = i + 1
	}
	rank(func(it *IndexItem) int64 { return it.Gain })

	out := &IndexReport{UpdatedAt: time.Now().UTC(), Items: list}
	for i := range out.Items {
		it := &out.Items[i]
		it.Rank = i + 1
		it.Change = it.PrevRank - it.Rank
		if totalPos > 0 && it.Gain > 0 {
			it.Share = float64(it.Gain) / float64(totalPos)
		}
	}
	return out, nil
}
