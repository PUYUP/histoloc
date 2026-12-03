package server

import (
	"context"
	"log"
	"sync"
	"time"
)

// resultCache keeps the results of slow statistics queries (Chromium: several seconds each).
//
// Only results that took at least minCost are kept, so ordinary projects are always computed
// live. A kept result is served as it is; a background loop recomputes it when its data has
// changed, so visitors wait only for a combination of filters nobody has asked for before.
type resultCache struct {
	// stamp changes when the project's data has changed; busy = it is changing right now
	stamp   func(ctx context.Context, project int64) (stamp string, busy bool, err error)
	minCost time.Duration

	mu      sync.Mutex
	entries map[string]*cacheEntry
	calls   map[string]*cacheCall // computations in progress, shared by identical requests
	slots   chan struct{}         // how many may run at once, so visitors cannot occupy the database
}

type compute func(ctx context.Context) (any, error)

type cacheEntry struct {
	project  int64
	run      compute
	val      any
	stamp    string
	at, used time.Time
}

type cacheCall struct {
	done chan struct{}
	val  any
	err  error
}

const (
	cacheMaxEntries = 500
	cacheKeepUnused = 7 * 24 * time.Hour
	cacheMaxAge     = 24 * time.Hour   // "last 90 days" moves on even without new commits
	cacheBusyAge    = 10 * time.Minute // refresh interval while churn is being computed
	computeTimeout  = 5 * time.Minute
)

func newResultCache(stamp func(context.Context, int64) (string, bool, error)) *resultCache {
	return &resultCache{stamp: stamp, minCost: time.Second, entries: map[string]*cacheEntry{}, calls: map[string]*cacheCall{}, slots: make(chan struct{}, 3)}
}

func (c *resultCache) get(ctx context.Context, project int64, key string, run compute) (any, error) {
	c.mu.Lock()
	if e, ok := c.entries[key]; ok {
		e.used = time.Now()
		c.mu.Unlock()
		return e.val, nil
	}
	call, ok := c.calls[key]
	if !ok {
		call = &cacheCall{done: make(chan struct{})}
		c.calls[key] = call
		// detached: the result is still wanted when this visitor leaves
		go c.compute(context.WithoutCancel(ctx), project, key, run, call)
	}
	c.mu.Unlock()
	select {
	case <-call.done:
		return call.val, call.err
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func (c *resultCache) compute(ctx context.Context, project int64, key string, run compute, call *cacheCall) {
	c.slots <- struct{}{}
	defer func() { <-c.slots }()
	ctx, cancel := context.WithTimeout(ctx, computeTimeout)
	defer cancel()
	stamp, _, stampErr := c.stamp(ctx, project) // before the query: a change meanwhile counts as new
	start := time.Now()
	call.val, call.err = run(ctx)
	now := time.Now()

	c.mu.Lock()
	delete(c.calls, key)
	if call.err == nil && stampErr == nil && now.Sub(start) >= c.minCost {
		if len(c.entries) >= cacheMaxEntries {
			c.dropOldest()
		}
		c.entries[key] = &cacheEntry{project: project, run: run, val: call.val, stamp: stamp, at: now, used: now}
	}
	c.mu.Unlock()
	close(call.done)
}

// dropOldest removes the entry nobody has asked for the longest. Caller holds mu.
func (c *resultCache) dropOldest() {
	oldest := ""
	for k, e := range c.entries {
		if oldest == "" || e.used.Before(c.entries[oldest].used) {
			oldest = k
		}
	}
	delete(c.entries, oldest)
}

// refresh recomputes outdated entries one after another, so it never takes more than one
// database connection.
func (c *resultCache) refresh(ctx context.Context) {
	type state struct {
		stamp string
		busy  bool
		err   error
	}
	states := map[int64]state{}
	c.mu.Lock()
	entries := make(map[string]*cacheEntry, len(c.entries))
	for k, e := range c.entries {
		if time.Since(e.used) > cacheKeepUnused {
			delete(c.entries, k)
			continue
		}
		copied := *e
		entries[k] = &copied
	}
	c.mu.Unlock()

	for k, e := range entries {
		if ctx.Err() != nil {
			return
		}
		st, ok := states[e.project]
		if !ok {
			st.stamp, st.busy, st.err = c.stamp(ctx, e.project)
			states[e.project] = st
		}
		age := time.Since(e.at)
		if st.err != nil || (st.stamp == e.stamp && age < cacheMaxAge && !(st.busy && age > cacheBusyAge)) {
			continue
		}
		rctx, cancel := context.WithTimeout(ctx, computeTimeout)
		val, err := e.run(rctx)
		cancel()
		if err != nil {
			log.Printf("cache: refresh %s: %v", k, err)
			continue
		}
		c.mu.Lock()
		if cur, ok := c.entries[k]; ok {
			cur.val, cur.stamp, cur.at = val, st.stamp, time.Now()
		}
		c.mu.Unlock()
	}
}
