package server

import (
	"context"
	"errors"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestResultCache(t *testing.T) {
	ctx := context.Background()
	stamp, busy := "1", false
	c := newResultCache(func(context.Context, int64) (string, bool, error) { return stamp, busy, nil })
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
