// Package server is the public HTTP API plus the embedded Svelte frontend.
package server

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/auth"
	"histoloc/api/internal/repourl"
	"histoloc/api/internal/store"
)

type Config struct {
	MaxRepoSizeMB   int64
	RefreshCooldown time.Duration
	SubmitPerHour   int
	GitHubToken     string
	PublicURL       string           // address visitors use, without trailing slash; needed for sign-in
	Providers       []*auth.Provider // empty = nobody can sign in
	AnonymousSubmit bool             // let visitors submit without signing in although they could
	TrustedProxies  []string         // whose X-Forwarded-For is believed
}

type Server struct {
	St     *store.Store
	Cfg    Config
	Web    fs.FS // built SvelteKit app (adapter-static)
	limits *rateLimiter
	cache  *resultCache
}

func New(st *store.Store, cfg Config, web fs.FS) *Server {
	return &Server{St: st, Cfg: cfg, Web: web, limits: &rateLimiter{hits: map[string][]time.Time{}}, cache: newResultCache(st.ChurnStamp, st)}
}

func (s *Server) Router() *gin.Engine {
	r := gin.New()
	if err := r.SetTrustedProxies(s.Cfg.TrustedProxies); err != nil {
		log.Fatalf("TRUSTED_PROXIES: %v", err)
	}
	// callbacks carry sign-in codes, which do not belong in a log
	skip := []string{"/api/health", "/auth/github/callback", "/auth/gitlab/callback"}
	r.Use(gin.Recovery(), gin.LoggerWithConfig(gin.LoggerConfig{SkipPaths: skip}), s.securityHeaders(), s.forceHTTPS, sameOrigin, compress)

	r.GET("/auth/:provider/login", s.signIn)
	r.GET("/auth/:provider/callback", s.callback)
	r.POST("/auth/logout", s.signOut)

	r.GET("/badge/*slug", s.badge)
	r.GET("/og/p/*slug", s.projectCard)
	r.GET("/og/compare.png", s.compareCard)
	r.GET("/robots.txt", s.robots)
	r.GET("/sitemap.xml", s.sitemap)
	r.GET("/llms.txt", s.llms)

	// pages draw from /api/, so crawlers may fetch it, but its JSON is no search result of its own
	api := r.Group("/api", func(c *gin.Context) { c.Header("X-Robots-Tag", "noindex") })
	api.GET("/health", func(c *gin.Context) {
		if err := s.St.DB.Ping(c); err != nil {
			c.JSON(503, gin.H{"ok": false})
			return
		}
		c.JSON(200, gin.H{"ok": true})
	})
	api.GET("/session", s.session)
	api.GET("/users/:provider/:login", s.profile)
	api.DELETE("/me", s.deleteMe)
	api.DELETE("/me/submissions/:id", s.removeSubmission)
	api.GET("/projects", s.listProjects)
	api.GET("/highlights", s.highlights)
	api.POST("/projects", s.submit)
	api.GET("/resolve", s.resolve)
	api.GET("/timeline", s.timeline)
	api.GET("/projects/:id", s.getProject)
	api.GET("/projects/:id/series", s.series)
	api.POST("/projects/:id/refresh", s.refresh)
	api.GET("/projects/:id/jobs", s.jobs)
	api.GET("/projects/:id/churn", s.churn)
	api.GET("/projects/:id/sizes", s.sizes)
	api.GET("/projects/:id/test-ratio", s.testRatio)
	api.GET("/projects/:id/simplify", s.simplify)
	api.GET("/projects/:id/benchmark", s.benchmark)
	api.GET("/org", s.org)
	api.GET("/orgs", s.orgs)
	api.GET("/index", s.index)
	api.GET("/ai", s.globalAI)
	api.GET("/projects/:id/churn/commits", s.behindBar)
	api.GET("/projects/:id/contributors", s.contributors)
	api.GET("/projects/:id/activity", s.activity)
	api.GET("/projects/:id/activity/commits", s.behindBar)
	api.GET("/projects/:id/activity/people", s.behindBar)
	api.GET("/projects/:id/hotspots", s.hotspots)
	api.GET("/projects/:id/ai", s.ai)
	api.GET("/projects/:id/risk", s.risk)
	api.GET("/projects/:id/life", s.life)
	api.GET("/projects/:id/survivors", s.survivors)
	api.GET("/projects/:id/languages", s.languages)
	api.GET("/projects/:id/events", s.events)
	api.GET("/snapshots/:id", s.snapshot)

	r.NoRoute(s.spa)
	return r
}

func id(c *gin.Context) (int64, bool) {
	v, err := strconv.ParseInt(c.Param("id"), 10, 64)
	if err != nil {
		c.JSON(400, gin.H{"error": "bad id"})
		return 0, false
	}
	return v, true
}

func fail(c *gin.Context, err error) {
	if errors.Is(err, pgx.ErrNoRows) {
		c.JSON(404, gin.H{"error": "not found"})
		return
	}
	_ = c.Error(err)
	c.JSON(500, gin.H{"error": "internal error"})
}

func (s *Server) listProjects(c *gin.Context) {
	ps, err := s.St.ListProjects(c)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, ps)
}

func (s *Server) highlights(c *gin.Context) {
	r, err := s.cache.get(c.Request.Context(), 0, "home|highlights", func(ctx context.Context) (any, error) {
		return s.St.Highlights(ctx)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/resolve?slug=github.com/user/repo -> {id}
func (s *Server) resolve(c *gin.Context) {
	pid, err := s.St.ProjectBySlug(c, strings.Trim(c.Query("slug"), "/"))
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, gin.H{"id": pid})
}

func (s *Server) getProject(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	p, err := s.St.GetProject(c, pid)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, p)
}

func (s *Server) series(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	kinds := strings.Split(c.DefaultQuery("kinds", "tag,head,daily"), ",")
	pts, err := s.St.Series(c, pid, kinds)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, pts)
}

// GET /api/projects/:id/churn?bucket=week&kinds=src,tests&count=pr|commit&algo=histogram|myers
func (s *Server) churn(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	bucket := c.DefaultQuery("bucket", "month")
	switch bucket {
	case "day", "week", "month", "quarter", "year":
	default:
		c.JSON(400, gin.H{"error": "bucket must be day, week, month, quarter or year"})
		return
	}
	kinds := kindsParam(c)
	count := c.DefaultQuery("count", "pr")
	if count != "pr" && count != "commit" {
		c.JSON(400, gin.H{"error": "count must be pr or commit"})
		return
	}
	switch c.DefaultQuery("algo", "histogram") {
	case "histogram":
	case "myers": // always every commit
		ch, err := s.St.ChurnMyers(c.Request.Context(), pid, bucket, kinds)
		if err != nil {
			fail(c, err)
			return
		}
		c.JSON(200, ch)
		return
	default:
		c.JSON(400, gin.H{"error": "algo must be histogram or myers"})
		return
	}
	ch, err := s.churnResult(c.Request.Context(), pid, bucket, kinds, count == "commit")
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, ch)
}

// GET /api/projects/:id/sizes?bucket=month&kinds=src,tests&count=pr|commit&algo=histogram|myers&series=
func (s *Server) sizes(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	bucket := c.DefaultQuery("bucket", "month")
	switch bucket {
	case "week", "month", "quarter", "year":
	default:
		c.JSON(400, gin.H{"error": "bucket must be week, month, quarter or year"})
		return
	}
	kinds := kindsParam(c)
	count := c.DefaultQuery("count", "pr")
	if count != "pr" && count != "commit" {
		c.JSON(400, gin.H{"error": "count must be pr or commit"})
		return
	}
	algo := c.DefaultQuery("algo", "histogram")
	if algo != "histogram" && algo != "myers" {
		c.JSON(400, gin.H{"error": "algo must be histogram or myers"})
		return
	}
	series := c.Query("series")
	myers := algo == "myers"
	perCommit := count == "commit"
	slices.Sort(kinds)
	key := fmt.Sprintf("sizes|%d|%s|%q|%q|%t|%t", pid, bucket, series, kinds, perCommit, myers)
	r, err := s.cache.get(c.Request.Context(), pid, key, func(ctx context.Context) (any, error) {
		return s.St.CommitSizes(ctx, pid, bucket, series, kinds, perCommit, myers)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/test-ratio?series=&count=pr|commit&algo=histogram|myers
func (s *Server) testRatio(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	count := c.DefaultQuery("count", "pr")
	if count != "pr" && count != "commit" {
		c.JSON(400, gin.H{"error": "count must be pr or commit"})
		return
	}
	algo := c.DefaultQuery("algo", "histogram")
	if algo != "histogram" && algo != "myers" {
		c.JSON(400, gin.H{"error": "algo must be histogram or myers"})
		return
	}
	series := c.Query("series")
	myers := algo == "myers"
	perCommit := count == "commit"
	key := fmt.Sprintf("testratio|%d|%q|%t|%t", pid, series, perCommit, myers)
	r, err := s.cache.get(c.Request.Context(), pid, key, func(ctx context.Context) (any, error) {
		return s.St.TestRatio(ctx, pid, series, perCommit, myers)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/simplify?series=&count=pr|commit&algo=histogram|myers
func (s *Server) simplify(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	count := c.DefaultQuery("count", "pr")
	if count != "pr" && count != "commit" {
		c.JSON(400, gin.H{"error": "count must be pr or commit"})
		return
	}
	algo := c.DefaultQuery("algo", "histogram")
	if algo != "histogram" && algo != "myers" {
		c.JSON(400, gin.H{"error": "algo must be histogram or myers"})
		return
	}
	series := c.Query("series")
	myers := algo == "myers"
	perCommit := count == "commit"
	key := fmt.Sprintf("simplify|%d|%q|%t|%t", pid, series, perCommit, myers)
	r, err := s.cache.get(c.Request.Context(), pid, key, func(ctx context.Context) (any, error) {
		return s.St.SimplifyWeeks(ctx, pid, series, perCommit, myers)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/benchmark
func (s *Server) benchmark(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	key := fmt.Sprintf("benchmark|%d", pid)
	r, err := s.cache.get(c.Request.Context(), pid, key, func(ctx context.Context) (any, error) {
		return s.St.Benchmark(ctx, pid)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/org?prefix=github.com/laravel
func (s *Server) org(c *gin.Context) {
	prefix := strings.Trim(c.Query("prefix"), "/")
	if prefix == "" {
		c.JSON(400, gin.H{"error": "prefix is required"})
		return
	}
	r, err := s.St.OrgPortfolio(c.Request.Context(), prefix)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/orgs
func (s *Server) orgs(c *gin.Context) {
	r, err := s.cache.get(c.Request.Context(), 0, "home|orgs", func(ctx context.Context) (any, error) {
		return s.St.ListOrgs(ctx)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/index
func (s *Server) index(c *gin.Context) {
	r, err := s.indexResult(c.Request.Context())
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/ai
func (s *Server) globalAI(c *gin.Context) {
	r, err := s.cache.get(c.Request.Context(), 0, "home|ai", func(ctx context.Context) (any, error) {
		return s.St.GlobalAI(ctx)
	})
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// The four statistics below go through the cache. Keys are built from the parsed parameters;
// the start of the period is worked out on every (re)computation.

func (s *Server) churnResult(ctx context.Context, pid int64, bucket string, kinds []string, perCommit bool) (any, error) {
	slices.Sort(kinds)
	key := fmt.Sprintf("churn|%d|%s|%q|%t", pid, bucket, kinds, perCommit)
	return s.cache.get(ctx, pid, key, func(ctx context.Context) (any, error) {
		return s.St.Churn(ctx, pid, bucket, kinds, perCommit)
	})
}

func (s *Server) people(ctx context.Context, what string, pid int64, f store.PeopleFilter, period string,
	run func(context.Context, store.PeopleFilter) (any, error)) (any, error) {
	slices.Sort(f.Kinds)
	key := fmt.Sprintf("%s|%d|%s|%q|%q|%t|%t|%t", what, pid, period, f.Series, f.Kinds, f.Bots, f.HideAI, f.Myers)
	return s.cache.get(ctx, pid, key, func(ctx context.Context) (any, error) {
		f := f
		f.Since, _ = periodStart(period)
		return run(ctx, f)
	})
}

func (s *Server) contributorsResult(ctx context.Context, pid int64, f store.PeopleFilter, period, sort string, limit int) (any, error) {
	if sort != "lines" {
		sort = "commits"
	}
	return s.people(ctx, fmt.Sprintf("contributors|%s|%d", sort, limit), pid, f, period,
		func(ctx context.Context, f store.PeopleFilter) (any, error) {
			return s.St.Contributors(ctx, pid, f, sort, limit)
		})
}

func (s *Server) activityResult(ctx context.Context, pid int64, f store.PeopleFilter, bucket string) (any, error) {
	f.Kinds = nil // counts commits, not lines, and always over the whole history
	return s.people(ctx, "activity|"+bucket, pid, f, "all",
		func(ctx context.Context, f store.PeopleFilter) (any, error) {
			return s.St.Activity(ctx, pid, bucket, f)
		})
}

func (s *Server) aiResult(ctx context.Context, pid int64, f store.PeopleFilter, bucket string) (*store.AIReport, error) {
	f.Bots, f.HideAI = false, false
	r, err := s.people(ctx, "ai|"+bucket, pid, f, "all",
		func(ctx context.Context, f store.PeopleFilter) (any, error) {
			return s.St.AIReport(ctx, pid, bucket, f)
		})
	if err != nil {
		return nil, err
	}
	return r.(*store.AIReport), nil
}

func (s *Server) hotspotsResult(ctx context.Context, pid int64, f store.PeopleFilter, period string, limit int) (any, error) {
	return s.people(ctx, fmt.Sprintf("hotspots|%d", limit), pid, f, period,
		func(ctx context.Context, f store.PeopleFilter) (any, error) { return s.St.Hotspots(ctx, pid, f, limit) })
}

// KeepWarm prepares what the project page asks for by default, for every listed project, and
// then keeps all cached results up to date until ctx ends.
func (s *Server) KeepWarm(ctx context.Context) {
	if ps, err := s.St.ListProjects(ctx); err != nil {
		log.Printf("cache: %v", err)
	} else {
		for _, p := range ps {
			if err := s.warm(ctx, p.ID); err != nil && ctx.Err() == nil {
				log.Printf("cache: warm project %d: %v", p.ID, err)
			}
		}
	}
	var pruned time.Time
	t := time.NewTicker(time.Minute)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			s.cache.refresh(ctx)
			if time.Since(pruned) > time.Hour {
				pruned = time.Now()
				if err := s.St.PruneResults(ctx, cacheKeepUnused, 2000); err != nil {
					log.Printf("cache: %v", err)
				}
			}
		}
	}
}

// warm mirrors the defaults of web/src/routes/p/[...slug]/+page.svelte (autoBucket, visible, ...).
func (s *Server) warm(ctx context.Context, pid int64) error {
	days, err := s.St.SpanDays(ctx, pid)
	if err != nil {
		return err
	}
	bucket := "quarter"
	if days < 150 {
		bucket = "week"
	} else if days < 4*365 {
		bucket = "month"
	}
	f := func() store.PeopleFilter { return store.PeopleFilter{Kinds: []string{"src", "tests"}} }
	if _, err := s.churnResult(ctx, pid, bucket, f().Kinds, false); err != nil {
		return err
	}
	if _, err := s.contributorsResult(ctx, pid, f(), "all", "commits", 25); err != nil {
		return err
	}
	if _, err := s.activityResult(ctx, pid, f(), bucket); err != nil {
		return err
	}
	if _, err := s.aiResult(ctx, pid, f(), bucket); err != nil {
		return err
	}
	if _, err := s.riskResult(ctx, pid); err != nil {
		return err
	}
	if _, err := s.lifeResult(ctx, pid); err != nil {
		return err
	}
	if _, err := s.languagesResult(ctx, pid, true); err != nil {
		return err
	}
	if _, err := s.survivorsResult(ctx, pid, store.SurvivorFilter{}); err != nil {
		return err
	}
	_, err = s.hotspotsResult(ctx, pid, f(), "all", 25)
	return err
}

// periodStart: nil = all time.
func periodStart(period string) (*time.Time, bool) {
	var t time.Time
	switch now := time.Now(); period {
	case "all":
		return nil, true
	case "5y":
		t = now.AddDate(-5, 0, 0)
	case "1y":
		t = now.AddDate(-1, 0, 0)
	case "90d":
		t = now.AddDate(0, 0, -90)
	default:
		return nil, false
	}
	return &t, true
}

// peopleFilter reads ?period=all|5y|1y|90d&series=&kinds=&bots=1&ai=0&algo=myers
func peopleFilter(c *gin.Context) (store.PeopleFilter, string, bool) {
	f := store.PeopleFilter{
		Series: c.Query("series"),
		Kinds:  kindsParam(c),
		Bots:   c.Query("bots") == "1",
		HideAI: c.Query("ai") == "0",
		Myers:  c.Query("algo") == "myers",
	}
	if f.Series == "all" {
		f.Series = ""
	}
	period := c.DefaultQuery("period", "all")
	if _, ok := periodStart(period); !ok {
		c.JSON(400, gin.H{"error": "period must be all, 5y, 1y or 90d"})
		return f, "", false
	}
	return f, period, true
}

// kindsParam drops unknown and repeated kinds, so that every distinct answer has one cache entry.
func kindsParam(c *gin.Context) []string {
	asked := strings.Split(c.DefaultQuery("kinds", "src,tests,vendor,docs,other"), ",")
	out := []string{}
	for _, k := range []string{"src", "tests", "vendor", "docs", "other"} {
		if slices.Contains(asked, k) {
			out = append(out, k)
		}
	}
	return out
}

// limitParam allows a few fixed sizes only, for the same reason.
func limitParam(c *gin.Context, def, max int) int {
	n, err := strconv.Atoi(c.Query("limit"))
	if err != nil || n <= 0 {
		return def
	}
	for _, size := range []int{10, 25, 50, 100} {
		if n <= size {
			return size
		}
	}
	return max
}

func (s *Server) contributors(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, period, ok := peopleFilter(c)
	if !ok {
		return
	}
	r, err := s.contributorsResult(c.Request.Context(), pid, f, period, c.DefaultQuery("sort", "commits"), limitParam(c, 25, 200))
	if err != nil {
		fail(c, err)
		return
	}
	if people, ok := r.(*store.Contributors); ok {
		if r, err = s.St.WithLogins(c.Request.Context(), pid, people); err != nil {
			fail(c, err)
			return
		}
	}
	c.JSON(200, r)
}

func (s *Server) activity(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, _, ok := peopleFilter(c)
	if !ok {
		return
	}
	bucket := c.DefaultQuery("bucket", "month")
	switch bucket {
	case "week", "month", "quarter", "year":
	default:
		c.JSON(400, gin.H{"error": "bucket must be week, month, quarter or year"})
		return
	}
	r, err := s.activityResult(c.Request.Context(), pid, f, bucket)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/activity/commits|people and /churn/commits, with the parameters of
// /activity and /churn plus ?at=2026-07-01&offset=50 (and series for churn): what is behind the
// bar that starts on that day, 50 at a time.
func (s *Server) behindBar(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, _, ok := peopleFilter(c)
	if !ok {
		return
	}
	churn := strings.HasSuffix(c.FullPath(), "/churn/commits")
	bucket := c.DefaultQuery("bucket", "month")
	from, err := time.Parse(time.DateOnly, c.Query("at"))
	to, ok := store.PeriodEnd(bucket, from)
	if err != nil || !ok || (bucket == "day" && !churn) {
		c.JSON(400, gin.H{"error": "at must be the first day of a week (Sunday), month, quarter or year, as bucket says"})
		return
	}
	offset, err := strconv.Atoi(c.DefaultQuery("offset", "0"))
	if err != nil || offset < 0 || offset > 10_000_000 {
		c.JSON(400, gin.H{"error": "bad offset"})
		return
	}
	const page = 50
	var r any
	switch {
	case churn:
		r, err = s.St.ChurnCommits(c, pid, f.Series, f.Kinds, c.Query("count") == "commit", f.Myers, from, to, offset, page)
	case strings.HasSuffix(c.FullPath(), "/people"):
		r, err = s.St.ActivityPeople(c, pid, f, from, to, offset, page)
	default:
		r, err = s.St.ActivityCommits(c, pid, f, from, to, offset, page)
	}
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

func (s *Server) riskResult(ctx context.Context, pid int64) (any, error) {
	return s.cache.get(ctx, pid, fmt.Sprintf("risk|%d", pid), func(ctx context.Context) (any, error) { return s.St.RiskReport(ctx, pid) })
}

func (s *Server) lifeResult(ctx context.Context, pid int64) (any, error) {
	return s.cache.get(ctx, pid, fmt.Sprintf("life|%d", pid), func(ctx context.Context) (any, error) { return s.St.LifeReport(ctx, pid) })
}

func (s *Server) languagesResult(ctx context.Context, pid int64, own bool) (any, error) {
	return s.cache.get(ctx, pid, fmt.Sprintf("languages|%d|%t", pid, own), func(ctx context.Context) (any, error) { return s.St.LanguageReport(ctx, pid, own) })
}

// GET /api/projects/:id/languages?count=own|all
func (s *Server) languages(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	r, err := s.languagesResult(c.Request.Context(), pid, c.Query("count") != "all")
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/life
func (s *Server) life(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	r, err := s.lifeResult(c.Request.Context(), pid)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// survivorsResult is kept for a month at most: its ages are counted from the first of the month.
func (s *Server) survivorsResult(ctx context.Context, pid int64, q store.SurvivorFilter) (any, error) {
	key := fmt.Sprintf("survivors|%d|%d|%t|%s|%s-%s", pid, q.Years, q.OldestFirst, time.Now().UTC().Format("2006-01"), q.From.Format("2006-01"), q.Before.Format("2006-01"))
	return s.cache.get(ctx, pid, key, func(ctx context.Context) (any, error) { return s.St.Survivors(ctx, pid, q, time.Now(), 25) })
}

// GET /api/projects/:id/survivors?years=10&sort=lines|oldest, or ?from=2008-01&to=2010-12 for the
// lines written in those months
func (s *Server) survivors(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	q := store.SurvivorFilter{OldestFirst: c.Query("sort") == "oldest"}
	var err error
	if sort := c.DefaultQuery("sort", "lines"); sort != "lines" && sort != "oldest" {
		c.JSON(400, gin.H{"error": "sort must be lines or oldest"})
		return
	}
	if c.Query("from") != "" || c.Query("to") != "" {
		var to time.Time
		var err2 error
		q.From, err = time.Parse("2006-01", c.Query("from"))
		to, err2 = time.Parse("2006-01", c.Query("to"))
		if err != nil || err2 != nil || to.Before(q.From) || q.From.Year() < 1970 || to.Year() > time.Now().Year()+1 {
			c.JSON(400, gin.H{"error": "from and to must be months like 2008-01, from not after to"})
			return
		}
		q.Before = to.AddDate(0, 1, 0)
	} else if q.Years, err = strconv.Atoi(c.DefaultQuery("years", "0")); err != nil || (q.Years != 0 && !slices.Contains(store.SurvivorYears, q.Years)) {
		c.JSON(400, gin.H{"error": "years must be 1, 2, 5, 10, 15 or 20"})
		return
	}
	r, err := s.survivorsResult(c.Request.Context(), pid, q)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/risk
func (s *Server) risk(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	r, err := s.riskResult(c.Request.Context(), pid)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

// GET /api/projects/:id/ai?bucket=month&series=&kinds=&algo=
func (s *Server) ai(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, _, ok := peopleFilter(c)
	if !ok {
		return
	}
	bucket := c.DefaultQuery("bucket", "month")
	switch bucket {
	case "week", "month", "quarter", "year":
	default:
		c.JSON(400, gin.H{"error": "bucket must be week, month, quarter or year"})
		return
	}
	r, err := s.aiResult(c.Request.Context(), pid, f, bucket)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

func (s *Server) hotspots(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, period, ok := peopleFilter(c)
	if !ok {
		return
	}
	r, err := s.hotspotsResult(c.Request.Context(), pid, f, period, limitParam(c, 25, 200))
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

func (s *Server) snapshot(c *gin.Context) {
	sid, ok := id(c)
	if !ok {
		return
	}
	sn, err := s.St.GetSnapshot(c, sid)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, sn)
}

func (s *Server) jobs(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	j, err := s.St.Jobs(c, pid)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, j)
}

// POST /api/projects {"url": "..."}: anyone may submit a public repository.
func (s *Server) submit(c *gin.Context) {
	var body struct {
		URL string `json:"url"`
	}
	if err := c.ShouldBindJSON(&body); err != nil {
		c.JSON(400, gin.H{"error": "body must be {\"url\": \"...\"}"})
		return
	}
	repo, err := repourl.Parse(body.URL)
	if err != nil {
		c.JSON(400, gin.H{"error": err.Error()})
		return
	}
	uid, err := s.user(c)
	if err != nil {
		fail(c, err)
		return
	}
	remember := func(pid int64) bool {
		if uid == 0 {
			return true
		}
		if err := s.St.AddSubmission(c, uid, pid); err != nil {
			fail(c, err)
			return false
		}
		return true
	}
	if pid, err := s.St.ProjectBySlug(c, repo.Slug()); err == nil {
		if remember(pid) {
			c.JSON(200, gin.H{"id": pid, "slug": repo.Slug(), "created": false})
		}
		return
	}
	who := "ip:" + c.ClientIP()
	if uid != 0 {
		who = fmt.Sprintf("user:%d", uid)
	} else if s.submitNeedsLogin() {
		c.JSON(401, gin.H{"error": "sign in to add a new repository", "login": true})
		return
	}
	if !s.limits.allow("submit:"+who, s.Cfg.SubmitPerHour, time.Hour) {
		c.JSON(429, gin.H{"error": fmt.Sprintf("limit is %d new repositories per hour", s.Cfg.SubmitPerHour)})
		return
	}
	var size *int64
	if repo.Host == "github.com" {
		info, status, err := s.githubRepo(c, repo)
		switch {
		case status == 404:
			c.JSON(404, gin.H{"error": "repository not found or private (only public repositories are supported)"})
			return
		case err != nil:
			// GitHub API unavailable/rate limited: accept, the scanner still enforces tag and blob limits
		default:
			if info.Private {
				c.JSON(400, gin.H{"error": "private repositories are not supported yet"})
				return
			}
			if s.Cfg.MaxRepoSizeMB > 0 && info.SizeKB > s.Cfg.MaxRepoSizeMB*1024 {
				c.JSON(413, gin.H{"error": fmt.Sprintf("repository is %d MB, limit for public submissions is %d MB",
					info.SizeKB/1024, s.Cfg.MaxRepoSizeMB)})
				return
			}
			size = &info.SizeKB
		}
	}
	pid, created, err := s.St.CreateUserProject(c, store.NewProject{
		URL: repo.URL(), Host: repo.Host, Slug: repo.Slug(), Name: repo.Name(), SizeKB: size,
	})
	if err != nil {
		fail(c, err)
		return
	}
	if !remember(pid) {
		return
	}
	c.JSON(map[bool]int{true: 201, false: 200}[created], gin.H{"id": pid, "slug": repo.Slug(), "created": created})
}

type ghRepo struct {
	SizeKB  int64 `json:"size"`
	Private bool  `json:"private"`
}

func (s *Server) githubRepo(ctx context.Context, r repourl.Repo) (*ghRepo, int, error) {
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, "GET", "https://api.github.com/repos/"+strings.Join(r.Path, "/"), nil)
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("User-Agent", "histoloc")
	if s.Cfg.GitHubToken != "" {
		req.Header.Set("Authorization", "Bearer "+s.Cfg.GitHubToken)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return nil, 0, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return nil, resp.StatusCode, fmt.Errorf("github api: %s", resp.Status)
	}
	var info ghRepo
	return &info, 200, json.NewDecoder(resp.Body).Decode(&info)
}

func (s *Server) refresh(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	n, next, err := s.St.Refresh(c, pid, s.Cfg.RefreshCooldown)
	if err != nil {
		fail(c, err)
		return
	}
	if n == 0 {
		c.JSON(202, gin.H{"queued": 0, "message": "already up to date or being checked", "next_allowed_at": next})
		return
	}
	c.JSON(202, gin.H{"queued": n})
}

// GET /api/projects/:id/events: server-sent events with job progress every 2s.
func (s *Server) events(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	c.Header("Content-Type", "text/event-stream")
	c.Header("Cache-Control", "no-cache")
	c.Header("X-Accel-Buffering", "no")
	t := time.NewTicker(2 * time.Second)
	defer t.Stop()
	deadline := time.After(10 * time.Minute) // clients reconnect automatically
	for {
		j, err := s.St.Jobs(c, pid)
		if err != nil {
			return
		}
		b, _ := json.Marshal(j)
		if _, err := fmt.Fprintf(c.Writer, "event: jobs\ndata: %s\n\n", b); err != nil {
			return
		}
		c.Writer.Flush()
		select {
		case <-c.Request.Context().Done():
			return
		case <-deadline:
			return
		case <-t.C:
		}
	}
}

// spa serves the built frontend; unknown paths fall back to index.html (client-side routing).
func (s *Server) spa(c *gin.Context) {
	if strings.HasPrefix(c.Request.URL.Path, "/api/") || strings.HasPrefix(c.Request.URL.Path, "/auth/") {
		c.JSON(404, gin.H{"error": "not found"})
		return
	}
	p := strings.TrimPrefix(c.Request.URL.Path, "/")
	if p == "" {
		p = "index.html"
	}
	if st, err := fs.Stat(s.Web, p); err != nil || st.IsDir() || p == "index.html" {
		// written directly: http.FileServer would redirect /index.html to /
		b, err := fs.ReadFile(s.Web, "index.html")
		if err != nil {
			c.String(503, "frontend not built")
			return
		}
		m := s.metaFor(c.Request.Context(), c.Request.URL)
		status := 200
		if m.down {
			// a database hiccup must not tell search engines to drop a real page: 503 asks them to come back
			status = 503
			c.Header("Retry-After", "300")
		}
		c.Header("Cache-Control", "no-cache")
		c.Data(status, "text/html; charset=utf-8", s.withMeta(b, m))
		return
	}
	if strings.HasPrefix(p, "_app/immutable/") {
		c.Header("Cache-Control", "public, max-age=31536000, immutable")
	}
	c.FileFromFS(p, http.FS(s.Web))
}

type rateLimiter struct {
	mu   sync.Mutex
	hits map[string][]time.Time
}

func (l *rateLimiter) allow(key string, n int, per time.Duration) bool {
	if n <= 0 {
		return true
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	if len(l.hits) > 10_000 { // forget visitors who are long gone
		for k, v := range l.hits {
			if len(v) == 0 || now.Sub(v[len(v)-1]) > per {
				delete(l.hits, k)
			}
		}
	}
	kept := l.hits[key][:0]
	for _, t := range l.hits[key] {
		if now.Sub(t) < per {
			kept = append(kept, t)
		}
	}
	if len(kept) >= n {
		l.hits[key] = kept
		return false
	}
	l.hits[key] = append(kept, now)
	return true
}
