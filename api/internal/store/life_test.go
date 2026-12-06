package store

import (
	"math"
	"testing"
	"time"
)

func TestSurvival(t *testing.T) {
	val := func(p *float64) float64 {
		if p == nil {
			return -1
		}
		return math.Round(*p*1000) / 1000
	}
	check := func(name string, recs []lifeRecord, ages []int, want ...float64) {
		t.Helper()
		got := survival(recs, nil, ages)
		for i := range want {
			if val(got[i]) != want[i] {
				t.Errorf("%s: at %d days %v, want %v", name, ages[i], val(got[i]), want[i])
			}
		}
	}
	// everything watched for long enough: plain shares
	check("complete", []lifeRecord{{born: 100, end: 400, deaths: []lineDeath{{5, 10}, {30, 20}, {200, 30}}}}, []int{7, 30, 90, 365}, 0.9, 0.7, 0.7, 0.4)
	// 100 lines watched 10 days, 100 for 100 days with half of them gone on day 50
	check("censored", []lifeRecord{{born: 100, end: 10}, {born: 100, end: 100, deaths: []lineDeath{{50, 50}}}}, []int{7, 30, 90, 365}, 1, 1, 0.5, -1)
	// the old few must not speak for the many young
	check("too few old ones", []lifeRecord{{born: 1000, end: 40}, {born: 10, end: 900, deaths: []lineDeath{{60, 10}}}}, []int{7, 30, 90}, 1, 1, -1)
	// all gone at once, long observed: zero, not "unknown"
	check("all gone", []lifeRecord{{born: 50, end: 500, deaths: []lineDeath{{1, 50}}}}, []int{7, 365}, 0, 0)
	check("weights", nil, []int{7}, -1)
}

func TestLifeReport(t *testing.T) {
	d := func(y, m, day int) int {
		return int(time.Date(y, time.Month(m), day, 0, 0, 0, 0, time.UTC).Unix() / 86400)
	}
	until := d(2026, 6, 30)
	recs := []lifeRecord{
		{day: d(2020, 3, 1), born: 1000, end: until - d(2020, 3, 1), deaths: []lineDeath{{365, 400}, {2000, 100}}},
		{day: d(2025, 1, 10), born: 500, end: until - d(2025, 1, 10), deaths: []lineDeath{{20, 100}}},
	}
	r := &LifeReport{Ages: lifeAges}
	r.fill(recs, until)
	if r.Written != 1500 || r.Today != 900 || len(r.Cohorts) != 2 || r.Cohorts[0].Label != "2020" || r.Cohorts[0].Today != 500 || r.AI != nil {
		t.Fatalf("%+v", r)
	}
	last := r.Layers[len(r.Layers)-1]
	if last.Lines[0] != 500 || last.Lines[1] != 400 || !last.At.Equal(dayTime(until)) || r.Layers[0].Lines[0] != 1000 {
		t.Errorf("layers %+v .. %+v", r.Layers[0], last)
	}

	// a clear difference stays clear, the same fate stays the same, and the answer does not vary
	group := func(g, commits, dieAt, share int) (out []lifeRecord) {
		for i := range commits {
			day := until - 100 - i%50
			out = append(out, lifeRecord{day: day, born: 100, end: until - day, group: g, deaths: []lineDeath{{dieAt, int64(share + i%7)}}})
		}
		return
	}
	c := compareAI(append(group(1, 60, 10, 50), group(0, 200, 10, 5)...), lifeAges)
	if c == nil || *c.With.High[1] >= *c.Others.Low[1] || *c.With.Low[1] > *c.With.Alive[1] || *c.With.High[1] < *c.With.Alive[1] || c.With.Alive[4] != nil {
		t.Fatalf("%+v", c)
	}
	again := compareAI(append(group(1, 60, 10, 50), group(0, 200, 10, 5)...), lifeAges)
	if *again.With.Low[1] != *c.With.Low[1] {
		t.Error("interval changes from run to run")
	}
	if compareAI(append(group(1, 5, 10, 50), group(0, 200, 10, 5)...), lifeAges) != nil {
		t.Error("compared five commits")
	}
}

func TestMonthlyChurn(t *testing.T) {
	d := func(y, m, day int) int {
		return int(time.Date(y, time.Month(m), day, 0, 0, 0, 0, time.UTC).Unix() / 86400)
	}
	round := func(p *float64) float64 {
		if p == nil {
			return -1
		}
		return math.Round(*p*1000) / 1000
	}
	until := d(2026, 6, 30)
	recs := []lifeRecord{
		// Jan: 100 lines, 20 die within 14d, 30 die at 20d (so 50% within 28d)
		{day: d(2026, 1, 10), born: 100, end: until - d(2026, 1, 10), deaths: []lineDeath{{10, 20}, {20, 30}, {60, 10}}},
		// Jun 10: 20 days before until -> 14d known (0.25), 28d unknown (nil)
		{day: d(2026, 6, 10), born: 200, end: until - d(2026, 6, 10), deaths: []lineDeath{{7, 50}}},
		// Jun 25: 5 days before until -> censored for 28d, and for Jun overall 200/400=50% >= 10% watched for 14d
		// Let's put a separate July-like too-young case by testing a single recent month below.
	}
	got := monthlyChurn(recs)
	if len(got) != 2 {
		t.Fatalf("got %d months, want 2: %+v", len(got), got)
	}
	if !got[0].At.Equal(time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)) || got[0].Written != 100 || round(got[0].Weeks2) != 0.2 || round(got[0].Weeks4) != 0.5 {
		t.Errorf("jan = %+v", got[0])
	}
	if !got[1].At.Equal(time.Date(2026, 6, 1, 0, 0, 0, 0, time.UTC)) || got[1].Written != 200 || round(got[1].Weeks2) != 0.25 || got[1].Weeks4 != nil {
		t.Errorf("jun = %+v", got[1])
	}

	// Month too young for even 14 days is omitted.
	tooYoung := []lifeRecord{{day: d(2026, 6, 25), born: 100, end: 5, deaths: []lineDeath{{2, 10}}}}
	if got := monthlyChurn(tooYoung); len(got) != 0 {
		t.Errorf("tooYoung = %+v, want empty", got)
	}
}
