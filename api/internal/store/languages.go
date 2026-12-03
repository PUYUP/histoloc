package store

import (
	"context"
	"slices"
	"sort"
	"time"
)

// LanguageReport is the lines of code per language over time.
type LanguageReport struct {
	Languages []string         `json:"languages"` // most important first; the rest is "Other"
	Points    []LanguagePoint  `json:"points"`
	Today     []LanguageAmount `json:"today"` // every language, largest first
}

type LanguagePoint struct {
	At    time.Time `json:"at"`
	Lines []int64   `json:"lines"` // per language, then one for all others
}

type LanguageAmount struct {
	Language string `json:"language"`
	Lines    int64  `json:"lines"`
	YearAgo  *int64 `json:"year_ago"` // null when the project is younger
}

const (
	maxLanguages      = 5 // neighbours in the first five series colours stay apart for everyone
	maxLanguagePoints = 120
)

// LanguageReport counts source and tests only (own), or all code with vendored, example and
// generated files.
func (s *Store) LanguageReport(ctx context.Context, project int64, own bool) (*LanguageReport, error) {
	r := &LanguageReport{Languages: []string{}, Points: []LanguagePoint{}, Today: []LanguageAmount{}}
	rows, err := s.DB.Query(ctx, `
SELECT sn.id, so.id, so.include_head, sn.kind = 'tag', COALESCE(sn.v_major, 0), COALESCE(sn.v_minor, 0), COALESCE(sn.v_patch, 0), sn.committed_at
  FROM snapshots sn JOIN sources so ON so.id = sn.source_id
 WHERE so.project_id = $1 AND sn.status = 'done' AND sn.committed_at IS NOT NULL AND NOT sn.prerelease AND (sn.kind <> 'tag' OR NOT so.sample_daily)
 ORDER BY sn.committed_at, sn.id`, project)
	if err != nil {
		return nil, err
	}
	var ps []sourcePoint
	var ids []int64
	for rows.Next() {
		var id int64
		var p sourcePoint
		if err := rows.Scan(&id, &p.source, &p.head, &p.tag, &p.version[0], &p.version[1], &p.version[2], &p.At); err != nil {
			rows.Close()
			return nil, err
		}
		ps, ids = append(ps, p), append(ids, id)
	}
	if rows.Close(); rows.Err() != nil || len(ps) == 0 {
		return r, rows.Err()
	}
	all := moments(ps)
	ms := thinBy(all, maxLanguagePoints, func(m moment) time.Time { return m.at })
	// the state a year before the last one, exactly
	var yearAgo *moment
	for i := range all {
		if !all[i].at.After(all[len(all)-1].at.AddDate(-1, 0, 0)) {
			yearAgo = &all[i]
		}
	}
	want := map[int64]bool{}
	need := func(m moment) {
		for _, i := range m.members {
			want[ids[i]] = true
		}
	}
	for _, m := range ms {
		need(m)
	}
	if yearAgo != nil {
		need(*yearAgo)
	}
	list := make([]int64, 0, len(want))
	for id := range want {
		list = append(list, id)
	}
	kinds := []string{"src", "tests"}
	if !own {
		kinds = append(kinds, "vendor", "docs", "examples", "generated")
	}
	rows, err = s.DB.Query(ctx, `SELECT snapshot_id, language, sum(code)::bigint FROM snapshot_stats
		WHERE snapshot_id = ANY($1) AND kind = ANY($2) GROUP BY 1, 2 HAVING sum(code) > 0`, list, kinds)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	stats := map[int64]map[string]int64{}
	for rows.Next() {
		var id, n int64
		var lang string
		if err := rows.Scan(&id, &lang, &n); err != nil {
			return nil, err
		}
		if stats[id] == nil {
			stats[id] = map[string]int64{}
		}
		stats[id][lang] = n
	}
	if rows.Err() != nil {
		return nil, rows.Err()
	}
	at := func(m moment) map[string]int64 {
		sum := map[string]int64{}
		for _, i := range m.members {
			for l, n := range stats[ids[i]] {
				sum[l] += n
			}
		}
		return sum
	}
	var before map[string]int64
	if yearAgo != nil {
		before = at(*yearAgo)
	}
	sums := make([]map[string]int64, len(ms))
	for i, m := range ms {
		sums[i] = at(m)
	}
	r.fill(ms, sums, before)
	return r, nil
}

func (r *LanguageReport) fill(ms []moment, sums []map[string]int64, before map[string]int64) {
	// a language matters by the largest share it ever had, so one that was replaced still shows
	peak := map[string]float64{}
	for _, sum := range sums {
		total := int64(0)
		for _, n := range sum {
			total += n
		}
		for l, n := range sum {
			peak[l] = max(peak[l], float64(n)/float64(total))
		}
	}
	names := make([]string, 0, len(peak))
	for l := range peak {
		names = append(names, l)
	}
	sort.Slice(names, func(i, j int) bool {
		if peak[names[i]] != peak[names[j]] {
			return peak[names[i]] > peak[names[j]]
		}
		return names[i] < names[j]
	})
	r.Languages = append(r.Languages, names[:min(len(names), maxLanguages)]...)
	for i, m := range ms {
		p := LanguagePoint{At: m.at, Lines: make([]int64, len(r.Languages)+1)}
		for l, n := range sums[i] {
			k := slices.Index(r.Languages, l)
			if k < 0 {
				k = len(r.Languages)
			}
			p.Lines[k] += n
		}
		r.Points = append(r.Points, p)
	}
	for l, n := range sums[len(sums)-1] {
		a := LanguageAmount{Language: l, Lines: n}
		if before != nil {
			b := before[l]
			a.YearAgo = &b
		}
		r.Today = append(r.Today, a)
	}
	sort.Slice(r.Today, func(i, j int) bool {
		if r.Today[i].Lines != r.Today[j].Lines {
			return r.Today[i].Lines > r.Today[j].Lines
		}
		return r.Today[i].Language < r.Today[j].Language
	})
}
