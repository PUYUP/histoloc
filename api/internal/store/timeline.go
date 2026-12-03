package store

import (
	"context"
	"time"
)

// TimelinePoint is the size of a whole project on a day.
type TimelinePoint struct {
	At    time.Time `json:"at"`
	Code  int64     `json:"code"` // all kinds, as in "Code today"
	Src   int64     `json:"src"`
	Tests int64     `json:"tests"`
}

// Timeline is one line per project: the sum of its repositories.
type Timeline struct {
	ID          int64           `json:"id"`
	Slug        string          `json:"slug"`
	Name        string          `json:"name"`
	Description string          `json:"description"`
	Latest      Totals          `json:"latest"`
	Points      []TimelinePoint `json:"points"`
}

const maxTimelinePoints = 400

// Headline is the name and current size of a project: cheap enough for every page view.
func (s *Store) Headline(ctx context.Context, slug string) (*Timeline, error) {
	var t Timeline
	err := s.DB.QueryRow(ctx, `
SELECT p.id, p.slug, p.name, p.description, COALESCE(sum(st.files), 0)::bigint, COALESCE(sum(st.code), 0)::bigint,
       COALESCE(sum(st.comment), 0)::bigint, COALESCE(sum(st.blank), 0)::bigint
  FROM projects p
  LEFT JOIN LATERAL (SELECT sn.id FROM snapshots sn JOIN sources so ON so.id = sn.source_id
                      WHERE so.project_id = p.id AND sn.kind = 'head' AND sn.status = 'done') h ON true
  LEFT JOIN snapshot_stats st ON st.snapshot_id = h.id
 WHERE p.slug = $1 GROUP BY p.id`, slug).
		Scan(&t.ID, &t.Slug, &t.Name, &t.Description, &t.Latest.Files, &t.Latest.Code, &t.Latest.Comment, &t.Latest.Blank)
	return &t, err
}

// sourcePoint is one scanned snapshot of one repository.
type sourcePoint struct {
	TimelinePoint
	source  int64
	head    bool // the source tracks HEAD, i.e. it is still alive
	tag     bool
	version [3]int32
}

func (s *Store) Timeline(ctx context.Context, slug string) (*Timeline, error) {
	t, err := s.Headline(ctx, slug)
	if err != nil {
		return nil, err
	}
	rows, err := s.DB.Query(ctx, `
SELECT so.id, so.include_head, sn.kind = 'tag', COALESCE(sn.v_major, 0), COALESCE(sn.v_minor, 0), COALESCE(sn.v_patch, 0), sn.committed_at,
       k.code, k.src, k.tests
  FROM snapshots sn JOIN sources so ON so.id = sn.source_id
  CROSS JOIN LATERAL (SELECT COALESCE(sum(code), 0)::bigint code, COALESCE(sum(code) FILTER (WHERE kind = 'src'), 0)::bigint src,
                             COALESCE(sum(code) FILTER (WHERE kind = 'tests'), 0)::bigint tests
                        FROM snapshot_stats WHERE snapshot_id = sn.id) k
 WHERE so.project_id = $1 AND sn.status = 'done' AND sn.committed_at IS NOT NULL AND NOT sn.prerelease
   AND (sn.kind <> 'tag' OR NOT so.sample_daily)
 ORDER BY sn.committed_at, sn.id`, t.ID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ps []sourcePoint
	for rows.Next() {
		var p sourcePoint
		if err := rows.Scan(&p.source, &p.head, &p.tag, &p.version[0], &p.version[1], &p.version[2], &p.At, &p.Code, &p.Src, &p.Tests); err != nil {
			return nil, err
		}
		ps = append(ps, p)
	}
	t.Points = thin(combine(ps), maxTimelinePoints)
	return t, rows.Err()
}

// combine adds up the repositories of a project at every date (points are in time order).
//   - A repository counts with its latest known size from its first snapshot on.
//   - One that does not track HEAD is a predecessor (Laravel 1-3) and ends where its successor begins.
//   - Releases of an old branch published after a newer one are left out; they would zig-zag.
func combine(ps []sourcePoint) []TimelinePoint {
	var successor time.Time
	for _, p := range ps {
		if p.head {
			successor = p.At
			break
		}
	}
	last := map[int64]sourcePoint{}
	newest := map[int64][3]int32{}
	out := []TimelinePoint{}
	for _, p := range ps {
		if !p.head && !successor.IsZero() && !p.At.Before(successor) {
			continue
		}
		if p.tag {
			v, w := p.version, newest[p.source]
			if v[0] < w[0] || v[0] == w[0] && (v[1] < w[1] || v[1] == w[1] && v[2] < w[2]) {
				continue
			}
			newest[p.source] = v
		}
		if p.head {
			for id, l := range last {
				if !l.head {
					delete(last, id)
				}
			}
		}
		last[p.source] = p
		sum := TimelinePoint{At: p.At}
		for _, l := range last {
			sum.Code, sum.Src, sum.Tests = sum.Code+l.Code, sum.Src+l.Src, sum.Tests+l.Tests
		}
		if n := len(out); n > 0 && out[n-1].At.Equal(sum.At) {
			out[n-1] = sum
		} else {
			out = append(out, sum)
		}
	}
	return out
}

// thin keeps the last point of at most n equal spans of time, and the first point.
func thin(ps []TimelinePoint, n int) []TimelinePoint {
	if len(ps) <= n {
		return ps
	}
	t0, span := ps[0].At, ps[len(ps)-1].At.Sub(ps[0].At)
	slot := func(p TimelinePoint) int { return min(int(float64(p.At.Sub(t0))/float64(span)*float64(n-1)), n-2) }
	out := []TimelinePoint{ps[0]}
	for i, p := range ps {
		if i == len(ps)-1 || slot(ps[i+1]) != slot(p) {
			out = append(out, p)
		}
	}
	return out
}

// Growth compares the size now with the size a while ago; ok = false when the project is younger.
func (t *Timeline) Growth(ago time.Duration) (percent float64, ok bool) {
	if len(t.Points) == 0 {
		return 0, false
	}
	now := t.Points[len(t.Points)-1]
	cut := time.Now().Add(-ago)
	for i := len(t.Points) - 1; i >= 0; i-- {
		if p := t.Points[i]; !p.At.After(cut) {
			if p.Code == 0 {
				return 0, false
			}
			return 100 * float64(now.Code-p.Code) / float64(p.Code), true
		}
	}
	return 0, false
}
