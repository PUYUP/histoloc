package store

import (
	"testing"
	"time"
)

func TestCombine(t *testing.T) {
	d := func(n int) time.Time { return time.Date(2026, 1, n, 0, 0, 0, 0, time.UTC) }
	p := func(day int, src, code int64, head bool) sourcePoint {
		return sourcePoint{TimelinePoint: TimelinePoint{At: d(day), Code: code}, source: src, head: head}
	}
	check := func(name string, ps []sourcePoint, want ...int64) {
		t.Helper()
		got := combine(ps)
		ok := len(got) == len(want)
		for i := 0; ok && i < len(want); i++ {
			ok = got[i].Code == want[i]
		}
		if !ok {
			t.Errorf("%s: got %v, want %v", name, got, want)
		}
	}
	check("framework and skeleton add up", []sourcePoint{p(1, 1, 100, true), p(2, 2, 10, true), p(3, 1, 120, true)}, 100, 110, 130)
	check("a successor replaces its predecessor", []sourcePoint{p(1, 1, 50, false), p(2, 1, 60, false), p(3, 2, 90, true), p(4, 1, 61, false), p(5, 2, 95, true)}, 50, 60, 90, 95)
	tag := func(day int, code int64, v ...int32) sourcePoint {
		x := p(day, 1, code, true)
		x.tag = true
		copy(x.version[:], v)
		return x
	}
	check("patches of an old branch are left out", []sourcePoint{tag(1, 10, 1, 0, 0), tag(2, 20, 2, 0, 0), tag(3, 11, 1, 0, 1), tag(4, 21, 2, 0, 1)}, 10, 20, 21)

	var long []TimelinePoint
	for i := range 5000 {
		long = append(long, TimelinePoint{At: d(1).AddDate(0, 0, i), Code: int64(i)})
	}
	if s := thin(long, 400); len(s) > 400 || s[0].Code != 0 || s[len(s)-1].Code != 4999 {
		t.Errorf("thin: %d points, %v .. %v", len(s), s[0], s[len(s)-1])
	}
}
