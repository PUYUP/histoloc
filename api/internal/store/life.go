package store

import (
	"context"
	"math/rand/v2"
	"slices"
	"sort"
	"time"
)

// LifeReport tells how long source and test lines live on the main branch.
type LifeReport struct {
	Series       []string         `json:"series"` // repositories it covers; empty = not computed
	Until        *time.Time       `json:"until"`
	Ages         []int            `json:"ages"`    // days; Alive lists below follow this order
	Alive        []*float64       `json:"alive"`   // share of all lines still there at each age, null = too young to say
	Written      int64            `json:"written"` // lines ever written
	Today        int64            `json:"today"`   // lines there today
	Cohorts      []LifeCohort     `json:"cohorts"` // by the time lines were written, oldest first
	Layers       []LifeLayer      `json:"layers"`  // lines of every cohort over time
	MonthlyChurn []LifeChurnMonth `json:"monthly_churn,omitempty"`
	AI           *LifeCompare     `json:"ai,omitempty"`
	Own          []string         `json:"own,omitempty"`     // directories counted although the statistics elsewhere call them vendor
	Missing      *LifeMissing     `json:"missing,omitempty"` // why Series is empty
}

// LifeChurnMonth is the share of a month's new lines that were changed or removed within 2 and 4 weeks.
type LifeChurnMonth struct {
	At      time.Time `json:"at"`
	Written int64     `json:"written"`
	Weeks2  *float64  `json:"weeks2,omitempty"`
	Weeks4  *float64  `json:"weeks4,omitempty"`
}

type LifeMissing struct {
	TooLarge bool  `json:"too_large"`
	Done     int64 `json:"done"` // commits read so far
	Total    int64 `json:"total"`
}

// lifeMissing explains an empty report: too many commits to follow, or not finished yet.
func (s *Store) lifeMissing(ctx context.Context, project int64) (*LifeMissing, error) {
	var m LifeMissing
	err := s.DB.QueryRow(ctx, `
SELECT COALESCE(bool_and(c.n > so.life_max), false), COALESCE(sum(c.n), 0)::bigint,
       COALESCE(sum(CASE WHEN c.n > so.life_max THEN 0 ELSE (SELECT count(*) FROM commit_edits e WHERE e.source_id = so.id AND e.parent = 0) END), 0)::bigint
  FROM sources so CROSS JOIN LATERAL (SELECT count(*) n FROM churn_pairs p WHERE p.source_id = so.id AND p.kind IN ('commit', 'side')) c
 WHERE so.project_id = $1 AND so.path_prefixes = '{""}'`, project).Scan(&m.TooLarge, &m.Total, &m.Done)
	m.Done = min(m.Done, m.Total)
	return &m, err
}

type LifeCohort struct {
	Label   string     `json:"label"` // 2024, Q3 2026, Nov 2026
	Written int64      `json:"written"`
	Today   int64      `json:"today"`
	Alive   []*float64 `json:"alive"`
}

type LifeLayer struct {
	At    time.Time `json:"at"`
	Lines []int64   `json:"lines"` // one per cohort
}

// LifeCompare puts lines of commits that credit an AI tool beside those of all other commits
// since the first one that does. The ranges are 95% intervals from resampling whole commits:
// lines of one commit share their fate, so counting lines would pretend to know more.
type LifeCompare struct {
	Since  time.Time `json:"since"`
	With   LifeGroup `json:"with"`
	Others LifeGroup `json:"others"`
}

type LifeGroup struct {
	Commits int64      `json:"commits"`
	Lines   int64      `json:"lines"`
	Alive   []*float64 `json:"alive"`
	Low     []*float64 `json:"low"`
	High    []*float64 `json:"high"`
	Weeks2  *float64   `json:"weeks2,omitempty"`
	Weeks4  *float64   `json:"weeks4,omitempty"`
}

var lifeAges = []int{7, 30, 90, 180, 365, 730, 1825, 3650}

const (
	lifeLayers     = 80
	lifeMinCommits = 20
	lifeMinLines   = 2000
	lifeResamples  = 200
	lifeAtRisk     = 0.1 // below this share of a group still under observation, say nothing
)

type lineDeath struct {
	age   int
	lines int64
}

// lifeRecord is the fate of the lines of one commit.
type lifeRecord struct {
	day    int // days since 1970
	born   int64
	end    int // age at which observation ends
	deaths []lineDeath
	group  int // 0 = others, 1 = credits an AI tool, -1 = not compared (merges, bots)
}

func dayTime(d int) time.Time { return time.Unix(int64(d)*86400, 0).UTC() }

func (s *Store) LifeReport(ctx context.Context, project int64) (*LifeReport, error) {
	r := &LifeReport{Series: []string{}, Ages: lifeAges, Cohorts: []LifeCohort{}, Layers: []LifeLayer{}}
	rows, err := s.DB.Query(ctx, `SELECT id, series, life_day, life_own FROM sources WHERE project_id = $1 AND life_head IS NOT NULL ORDER BY id`, project)
	if err != nil {
		return nil, err
	}
	end := map[int64]int{}
	for rows.Next() {
		var id int64
		var series string
		var day time.Time
		var own []string
		if err := rows.Scan(&id, &series, &day, &own); err != nil {
			rows.Close()
			return nil, err
		}
		r.Own = append(r.Own, own...)
		end[id] = int(day.Unix() / 86400)
		r.Series = append(r.Series, series)
		if r.Until == nil || day.After(*r.Until) {
			r.Until = &day
		}
	}
	if rows.Close(); rows.Err() != nil {
		return r, rows.Err()
	}
	if len(end) == 0 {
		r.Missing, err = s.lifeMissing(ctx, project)
		return r, err
	}
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}

	type key struct {
		source int64
		sha    string
	}
	at := map[key]int{}
	var recs []lifeRecord
	rows, err = s.DB.Query(ctx, `
SELECT b.source_id, b.sha, b.day, b.lines,
       COALESCE((SELECT CASE WHEN p.author_bot THEN -1 WHEN p.ai_tools <> '{}' THEN 1 ELSE 0 END FROM churn_pairs p
                  WHERE p.source_id = b.source_id AND p.kind IN ('commit', 'side') AND p.snapshot_id IS NULL AND p.new_sha = b.sha AND NOT p.is_merge LIMIT 1), -1)
  FROM line_births b JOIN sources so ON so.id = b.source_id
 WHERE b.source_id IN (`+src+`) AND (so.sample_since IS NULL OR b.day >= so.sample_since) -- the project may be younger than its repository
 ORDER BY 1, 2`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var id int64
		var sha []byte
		var day time.Time
		var rec lifeRecord
		if err := rows.Scan(&id, &sha, &day, &rec.born, &rec.group); err != nil {
			rows.Close()
			return nil, err
		}
		rec.day = int(day.Unix() / 86400)
		rec.end = max(0, end[id]-rec.day)
		at[key{id, string(sha)}] = len(recs)
		recs = append(recs, rec)
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}
	rows, err = s.DB.Query(ctx, `SELECT source_id, sha, age, lines FROM line_deaths WHERE source_id IN (`+src+`) ORDER BY 1, 2, 3`)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var id int64
		var sha []byte
		var d lineDeath
		if err := rows.Scan(&id, &sha, &d.age, &d.lines); err != nil {
			rows.Close()
			return nil, err
		}
		if i, ok := at[key{id, string(sha)}]; ok {
			recs[i].deaths = append(recs[i].deaths, d)
		}
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}
	r.fill(recs, int(r.Until.Unix()/86400))
	return r, nil
}

func (r *LifeReport) fill(recs []lifeRecord, until int) {
	if len(recs) == 0 {
		return
	}
	first := recs[0].day
	for _, x := range recs {
		first = min(first, x.day)
	}
	r.Alive = survival(recs, nil, r.Ages)

	// cohorts: years, or something shorter for a young project
	months := 12
	if span := until - first; span < 270 {
		months = 1
	} else if span < 3*365 {
		months = 3
	}
	start := func(day int) time.Time {
		t := dayTime(day)
		return time.Date(t.Year(), time.Month((int(t.Month())-1)/months*months+1), 1, 0, 0, 0, 0, time.UTC)
	}
	label := func(t time.Time) string {
		switch months {
		case 12:
			return t.Format("2006")
		case 3:
			return []string{"Q1 ", "Q2 ", "Q3 ", "Q4 "}[(int(t.Month())-1)/3] + t.Format("2006")
		}
		return t.Format("Jan 2006")
	}
	by := map[time.Time][]lifeRecord{}
	for _, x := range recs {
		by[start(x.day)] = append(by[start(x.day)], x)
	}
	starts := make([]time.Time, 0, len(by))
	for t := range by {
		starts = append(starts, t)
	}
	sort.Slice(starts, func(i, j int) bool { return starts[i].Before(starts[j]) })

	// layers: the last day of lifeLayers equal spans
	n := min(lifeLayers, until-first+1)
	r.Layers = make([]LifeLayer, n)
	slot := func(day int) int { return max(0, min(n-1, (day-first)*n/(until-first+1))) }
	change := make([][]int64, n)
	for i := range r.Layers {
		r.Layers[i] = LifeLayer{At: dayTime(min(until, first+((i+1)*(until-first+1)-1)/n)), Lines: make([]int64, len(starts))}
		change[i] = make([]int64, len(starts))
	}
	for c, t := range starts {
		co := LifeCohort{Label: label(t), Alive: survival(by[t], nil, r.Ages)}
		for _, x := range by[t] {
			co.Written += x.born
			co.Today += x.born
			change[slot(x.day)][c] += x.born
			for _, d := range x.deaths {
				co.Today -= d.lines
				change[slot(x.day+d.age)][c] -= d.lines
			}
		}
		r.Written += co.Written
		r.Today += co.Today
		r.Cohorts = append(r.Cohorts, co)
	}
	sum := make([]int64, len(starts))
	for i := range r.Layers {
		for c := range sum {
			sum[c] += change[i][c]
			r.Layers[i].Lines[c] = sum[c]
		}
	}
	r.MonthlyChurn = monthlyChurn(recs)
	r.AI = compareAI(recs, r.Ages)
}

var shortLifeAges = []int{14, 28}

// monthlyChurn computes, per UTC month of birth, the share of new lines already changed or
// removed within 2 weeks (14 days) and 4 weeks (28 days).
func monthlyChurn(recs []lifeRecord) []LifeChurnMonth {
	byMonth := map[time.Time][]lifeRecord{}
	for _, x := range recs {
		t := dayTime(x.day)
		m := time.Date(t.Year(), t.Month(), 1, 0, 0, 0, 0, time.UTC)
		byMonth[m] = append(byMonth[m], x)
	}
	months := make([]time.Time, 0, len(byMonth))
	for m := range byMonth {
		months = append(months, m)
	}
	sort.Slice(months, func(i, j int) bool { return months[i].Before(months[j]) })

	out := make([]LifeChurnMonth, 0, len(months))
	for _, m := range months {
		group := byMonth[m]
		var written int64
		for _, x := range group {
			written += x.born
		}
		if written == 0 {
			continue
		}
		s := survival(group, nil, shortLifeAges)
		if s[0] == nil && s[1] == nil {
			continue
		}
		item := LifeChurnMonth{At: m, Written: written}
		if s[0] != nil {
			v := 1 - *s[0]
			item.Weeks2 = &v
		}
		if s[1] != nil {
			v := 1 - *s[1]
			item.Weeks4 = &v
		}
		out = append(out, item)
	}
	return out
}

func compareAI(recs []lifeRecord, ages []int) *LifeCompare {
	since := -1
	for _, x := range recs {
		if x.group == 1 && (since < 0 || x.day < since) {
			since = x.day
		}
	}
	if since < 0 {
		return nil
	}
	var g [2][]lifeRecord
	for _, x := range recs {
		if x.group >= 0 && x.day >= since {
			g[x.group] = append(g[x.group], x)
		}
	}
	var out [2]LifeGroup
	for i := range g {
		out[i].Commits = int64(len(g[i]))
		for _, x := range g[i] {
			out[i].Lines += x.born
		}
		if out[i].Commits < lifeMinCommits || out[i].Lines < lifeMinLines {
			return nil
		}
		out[i].Alive = survival(g[i], nil, ages)
		out[i].Low, out[i].High = interval(g[i], ages)
		short := survival(g[i], nil, shortLifeAges)
		if short[0] != nil {
			v := 1 - *short[0]
			out[i].Weeks2 = &v
		}
		if short[1] != nil {
			v := 1 - *short[1]
			out[i].Weeks4 = &v
		}
	}
	return &LifeCompare{Since: dayTime(since), With: out[1], Others: out[0]}
}

// survival is the Kaplan-Meier estimate: lines that are still there when observation ends count
// as alive up to that age and say nothing about later. weight = how often each record counts.
func survival(recs []lifeRecord, weight []int, ages []int) []*float64 {
	last := 0
	for _, x := range recs {
		last = max(last, x.end)
	}
	last = min(last, ages[len(ages)-1])
	died, left := make([]float64, last+2), make([]float64, last+2) // beyond the last age all is one
	total := 0.0
	for i, x := range recs {
		w := 1.0
		if weight != nil {
			w = float64(weight[i])
		}
		if w == 0 {
			continue
		}
		rest := float64(x.born)
		total += w * rest
		for _, d := range x.deaths {
			n := min(float64(d.lines), rest)
			died[min(d.age, last+1)] += w * n
			rest -= n
		}
		left[min(x.end, last+1)] += w * rest
	}
	out := make([]*float64, len(ages))
	if total == 0 {
		return out
	}
	s, risk, a := 1.0, total, 0
	for i, age := range ages {
		for ; a <= min(age, last+1); a++ {
			if risk > 0 {
				s *= 1 - died[a]/risk
			}
			risk -= died[a] + left[a]
		}
		// enough lines must have been watched for this long
		if age > last || !watched(recs, weight, age, total) {
			break
		}
		v := s
		out[i] = &v
	}
	return out
}

// watched: did observation cover this age for at least lifeAtRisk of the lines, alive or not?
func watched(recs []lifeRecord, weight []int, age int, total float64) bool {
	n := 0.0
	for i, x := range recs {
		if x.end >= age {
			w := 1.0
			if weight != nil {
				w = float64(weight[i])
			}
			n += w * float64(x.born)
		}
	}
	return n >= lifeAtRisk*total
}

func interval(recs []lifeRecord, ages []int) (low, high []*float64) {
	rng := rand.New(rand.NewPCG(1, 2)) // same data, same answer
	vals := make([][]float64, len(ages))
	weight := make([]int, len(recs))
	for range lifeResamples {
		clear(weight)
		for range recs {
			weight[rng.IntN(len(recs))]++
		}
		for i, v := range survival(recs, weight, ages) {
			if v != nil {
				vals[i] = append(vals[i], *v)
			}
		}
	}
	low, high = make([]*float64, len(ages)), make([]*float64, len(ages))
	for i, v := range vals {
		if len(v) < lifeResamples*9/10 {
			continue
		}
		slices.Sort(v)
		l, h := v[len(v)*25/1000], v[len(v)-1-len(v)*25/1000]
		low[i], high[i] = &l, &h
	}
	return
}
