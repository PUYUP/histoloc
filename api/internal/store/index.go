package store

import (
	"context"
	"sort"
	"time"
)

// IndexReport is a TIOBE-style weekly ranking of listed projects by net LOC (excluding comments & docs).
type IndexReport struct {
	UpdatedAt time.Time   `json:"updated_at"`
	Items     []IndexItem `json:"items"`
}

// IndexItem is one project's position in the weekly LOC index.
type IndexItem struct {
	ID       int64   `json:"id"`
	Slug     string  `json:"slug"`
	Name     string  `json:"name"`
	Rank     int     `json:"rank"`
	PrevRank int     `json:"prev_rank"`
	Change   int     `json:"change"`    // prev_rank - rank (+ = moved up, - = moved down)
	Gain     int64   `json:"gain"`      // net LOC added this week (without comments & docs)
	PrevGain int64   `json:"prev_gain"` // net LOC added last week
	Code     int64   `json:"code"`      // current LOC (without comments & docs)
	Share    float64 `json:"share"`     // share of positive weekly LOC gain across listed projects
}

// WeeklyIndex ranks all listed projects by net LOC added in the last 7 days vs the 7 days before.
func (s *Store) WeeklyIndex(ctx context.Context) (*IndexReport, error) {
	rows, err := s.DB.Query(ctx, latestCTE+`,
active_src AS (
    SELECT so.id, so.project_id
      FROM sources so
     WHERE so.include_head
        OR NOT EXISTS (SELECT 1 FROM sources s2 WHERE s2.project_id = so.project_id AND s2.include_head)
),
at7 AS (
    SELECT DISTINCT ON (a.id) a.project_id, sn.id AS snapshot_id
      FROM active_src a
      JOIN snapshots sn ON sn.source_id = a.id
     WHERE sn.status = 'done' AND sn.committed_at IS NOT NULL
       AND sn.committed_at <= now() - interval '7 days'
     ORDER BY a.id, sn.committed_at DESC, sn.id DESC
),
at14 AS (
    SELECT DISTINCT ON (a.id) a.project_id, sn.id AS snapshot_id
      FROM active_src a
      JOIN snapshots sn ON sn.source_id = a.id
     WHERE sn.status = 'done' AND sn.committed_at IS NOT NULL
       AND sn.committed_at <= now() - interval '14 days'
     ORDER BY a.id, sn.committed_at DESC, sn.id DESC
),
c0 AS (
    SELECT l.project_id, COALESCE(sum(st.code) FILTER (WHERE st.kind <> 'docs'), 0)::bigint AS code
      FROM latest l JOIN snapshot_stats st ON st.snapshot_id = l.id
     GROUP BY l.project_id
),
c7 AS (
    SELECT a.project_id, COALESCE(sum(st.code) FILTER (WHERE st.kind <> 'docs'), 0)::bigint AS code
      FROM at7 a JOIN snapshot_stats st ON st.snapshot_id = a.snapshot_id
     GROUP BY a.project_id
),
c14 AS (
    SELECT a.project_id, COALESCE(sum(st.code) FILTER (WHERE st.kind <> 'docs'), 0)::bigint AS code
      FROM at14 a JOIN snapshot_stats st ON st.snapshot_id = a.snapshot_id
     GROUP BY a.project_id
)
SELECT p.id, p.slug, p.name,
       COALESCE(c0.code, 0)::bigint,
       COALESCE(c7.code, COALESCE(c0.code, 0))::bigint,
       COALESCE(c14.code, COALESCE(c7.code, COALESCE(c0.code, 0)))::bigint
  FROM projects p
  LEFT JOIN c0 ON c0.project_id = p.id
  LEFT JOIN c7 ON c7.project_id = p.id
  LEFT JOIN c14 ON c14.project_id = p.id
 WHERE p.listed`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	type row struct {
		item   IndexItem
		code7  int64
	}
	var list []row
	var totalPos int64
	for rows.Next() {
		var r row
		var c0, c7, c14 int64
		if err := rows.Scan(&r.item.ID, &r.item.Slug, &r.item.Name, &c0, &c7, &c14); err != nil {
			return nil, err
		}
		r.item.Code = c0
		r.item.Gain = c0 - c7
		r.item.PrevGain = c7 - c14
		r.code7 = c7
		if r.item.Gain > 0 {
			totalPos += r.item.Gain
		}
		list = append(list, r)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// Assign previous week's rank.
	sort.Slice(list, func(i, j int) bool {
		if list[i].item.PrevGain != list[j].item.PrevGain {
			return list[i].item.PrevGain > list[j].item.PrevGain
		}
		if list[i].code7 != list[j].code7 {
			return list[i].code7 > list[j].code7
		}
		return list[i].item.Name < list[j].item.Name
	})
	for i := range list {
		list[i].item.PrevRank = i + 1
	}

	// Assign this week's rank.
	sort.Slice(list, func(i, j int) bool {
		if list[i].item.Gain != list[j].item.Gain {
			return list[i].item.Gain > list[j].item.Gain
		}
		if list[i].item.Code != list[j].item.Code {
			return list[i].item.Code > list[j].item.Code
		}
		return list[i].item.Name < list[j].item.Name
	})

	out := &IndexReport{UpdatedAt: time.Now().UTC(), Items: make([]IndexItem, len(list))}
	for i := range list {
		it := list[i].item
		it.Rank = i + 1
		it.Change = it.PrevRank - it.Rank
		if totalPos > 0 && it.Gain > 0 {
			it.Share = float64(it.Gain) / float64(totalPos)
		}
		out.Items[i] = it
	}
	return out, nil
}
