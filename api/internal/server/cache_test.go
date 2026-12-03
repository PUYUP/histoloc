package server

import (
	"context"
	"encoding/json"
	"errors"
	"reflect"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"histoloc/api/internal/store"
)

func TestResultCache(t *testing.T) {
	ctx := context.Background()
	stamp, busy := "1", false
	c := newResultCache(func(context.Context, int64) (string, bool, error) { return stamp, busy, nil }, nil)
	c.minCost = 20 * time.Millisecond
	var slowRuns, fastRuns atomic.Int64
	slow := func(context.Context) (any, error) { time.Sleep(30 * time.Millisecond); return slowRuns.Add(1), nil }
	fast := func(context.Context) (any, error) { return fastRuns.Add(1), nil }
	want := func(key string, run compute, v int64) {
		t.Helper()
		if got, err := c.get(ctx, 1, key, run); err != nil || got != v {
			t.Fatalf("%s: got %v, %v; want %d", key, got, err, v)
		}
	}

	// identical requests at the same time share one computation
	var wg sync.WaitGroup
	for range 5 {
		wg.Add(1)
		go func() { defer wg.Done(); _, _ = c.get(ctx, 1, "slow", slow) }()
	}
	wg.Wait()
	want("slow", slow, 1)

	// fast results are never kept
	want("fast", fast, 1)
	want("fast", fast, 2)

	// unchanged data: nothing to do; changed data: recomputed in the background
	c.refresh(ctx)
	want("slow", slow, 1)
	stamp = "2"
	want("slow", slow, 1)
	c.refresh(ctx)
	want("slow", slow, 2)

	// while data is changing, only old entries are recomputed
	busy = true
	c.refresh(ctx)
	want("slow", slow, 2)
	c.entries["slow"].at = time.Now().Add(-cacheBusyAge - time.Second)
	c.refresh(ctx)
	want("slow", slow, 3)

	// a visitor who leaves does not cancel the computation
	gone, cancel := context.WithCancel(ctx)
	cancel()
	var left atomic.Int64
	leave := func(cctx context.Context) (any, error) {
		time.Sleep(30 * time.Millisecond)
		return left.Add(1), cctx.Err()
	}
	if _, err := c.get(gone, 1, "left", leave); !errors.Is(err, context.Canceled) {
		t.Fatalf("want canceled, got %v", err)
	}
	time.Sleep(80 * time.Millisecond)
	want("left", leave, 1)

	// errors are not kept
	n := 0
	bad := func(context.Context) (any, error) {
		n++
		time.Sleep(25 * time.Millisecond)
		return nil, errors.New("x")
	}
	_, _ = c.get(ctx, 1, "bad", bad)
	_, _ = c.get(ctx, 1, "bad", bad)
	if n != 2 {
		t.Fatalf("error was cached")
	}

	// forgotten after a week without visitors
	c.entries["slow"].used = time.Now().Add(-cacheKeepUnused - time.Second)
	c.refresh(ctx)
	if _, ok := c.entries["slow"]; ok {
		t.Fatal("unused entry kept")
	}
}

type memResults struct {
	mu   sync.Mutex
	rows map[string]store.SavedResult
}

func (m *memResults) LoadResult(_ context.Context, key string) (*store.SavedResult, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if r, ok := m.rows[key]; ok {
		return &r, nil
	}
	return nil, nil
}

func (m *memResults) SaveResult(_ context.Context, r store.SavedResult) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.rows[r.Key] = r
	return nil
}

func (m *memResults) edit(key string, f func(*store.SavedResult)) {
	m.mu.Lock()
	defer m.mu.Unlock()
	r := m.rows[key]
	f(&r)
	m.rows[key] = r
}

func TestResultsSurviveARestart(t *testing.T) {
	ctx := context.Background()
	db := &memResults{rows: map[string]store.SavedResult{}}
	stamp := "1"
	start := func(build string) *resultCache {
		c := newResultCache(func(context.Context, int64) (string, bool, error) { return stamp, false, nil }, db)
		c.minCost, c.build = 20*time.Millisecond, build
		return c
	}
	var runs int64
	slow := func(context.Context) (any, error) {
		time.Sleep(30 * time.Millisecond)
		runs++
		return []store.Hotspot{{Path: "DEPS", Commits: runs}}, nil
	}
	ask := func(c *resultCache, want int64) {
		t.Helper()
		v, err := c.get(ctx, 1, "hotspots|x", slow)
		if err != nil || v.([]store.Hotspot)[0].Commits != want {
			t.Fatalf("got %v, %v; want %d", v, err, want)
		}
	}
	a := start("v1")
	ask(a, 1)
	for range 100 { // saved after the visitor has got the answer
		if r, _ := db.LoadResult(ctx, "hotspots|x"); r != nil {
			break
		}
		time.Sleep(5 * time.Millisecond)
	}

	// same program, same data: nothing is computed
	b := start("v1")
	ask(b, 1)
	b.refresh(ctx)
	ask(b, 1)
	if runs != 1 {
		t.Fatalf("%d runs", runs)
	}
	// data changed while the API was down: old answer at once, new one after the refresh
	stamp = "2"
	b = start("v1")
	ask(b, 1)
	b.refresh(ctx)
	ask(b, 2)
	// another program: the same
	b = start("v2")
	ask(b, 2)
	b.refresh(ctx)
	ask(b, 3)
	// and that was saved too
	ask(start("v2"), 3)

	// unusable rows are ignored
	for name, spoil := range map[string]func(*store.SavedResult){
		"damaged": func(r *store.SavedResult) { r.Body = []byte("{") }, "unknown type": func(r *store.SavedResult) { r.Type = "x" },
		"too old": func(r *store.SavedResult) { r.ComputedAt = time.Now().Add(-cacheKeepUnused - time.Hour) }, "other project": func(r *store.SavedResult) { r.Project = 2 },
	} {
		db.edit("hotspots|x", spoil)
		before := runs
		ask(start("v2"), before+1)
		if runs != before+1 {
			t.Errorf("%s: used anyway", name)
		}
		for i := 0; i < 100; i++ {
			if r, _ := db.LoadResult(ctx, "hotspots|x"); r.Project == 1 && r.Type == "hotspots" && time.Since(r.ComputedAt) < time.Minute && len(r.Body) > 1 {
				break
			}
			time.Sleep(5 * time.Millisecond)
		}
	}
}

func TestResultCodec(t *testing.T) {
	now := time.Now().UTC()
	people := &store.Contributors{People: []store.Contributor{{Name: "Ann", Components: []string{}}, {Name: "Bob"}}, Total: 2}
	if err := people.SetKeys([]string{"n:ann", "n:bob"}); err != nil {
		t.Fatal(err)
	}
	for _, v := range []any{
		people, &store.ChurnSeries{Buckets: []store.ChurnBucket{}}, &store.ChurnSeries{Buckets: []store.ChurnBucket{{Series: "a", At: now, Added: 5}}, Done: 3},
		&store.RiskReport{Since: &now, Components: []store.RiskComponent{{Component: "a", Last: now, Top: []store.RiskPerson{{Name: "Ann", Last: &now}}}}},
		&store.AIReport{First: &now, Buckets: []store.AIBucket{{At: now, Commits: 2}}, Tools: []store.AITool{}, Components: []store.AIComponent{}},
		&store.Timeline{Name: "x", Points: []store.TimelinePoint{{At: now, Code: 7}}}, []store.ActivityBucket{{At: now}}, []store.Hotspot{}, []store.Hotspot{{Path: "a", GoneAt: &now}},
	} {
		typ, body, err := encodeResult(v)
		if err != nil {
			t.Fatal(err)
		}
		back, err := decodeResult(typ, body)
		if err != nil || !reflect.DeepEqual(v, back) {
			t.Errorf("%s: %+v became %+v (%v)", typ, v, back, err)
		}
	}
	if b, _ := json.Marshal(people); strings.Contains(string(b), "n:ann") {
		t.Error("identity key in an answer")
	}
	if _, _, err := encodeResult(42); err == nil {
		t.Error("saved an unknown type")
	}
}
