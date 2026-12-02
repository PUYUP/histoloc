// Package server is the public HTTP API plus the embedded Svelte frontend.
package server

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/repourl"
	"histoloc/api/internal/store"
)

type Config struct {
	MaxRepoSizeMB   int64
	RefreshCooldown time.Duration
	SubmitPerHour   int
	GitHubToken     string
}

type Server struct {
	St     *store.Store
	Cfg    Config
	Web    fs.FS // built SvelteKit app (adapter-static)
	limits *rateLimiter
}

func New(st *store.Store, cfg Config, web fs.FS) *Server {
	return &Server{St: st, Cfg: cfg, Web: web, limits: &rateLimiter{hits: map[string][]time.Time{}}}
}

func (s *Server) Router() *gin.Engine {
	r := gin.New()
	r.Use(gin.Recovery(), gin.LoggerWithConfig(gin.LoggerConfig{SkipPaths: []string{"/api/health"}}))

	api := r.Group("/api")
	api.GET("/health", func(c *gin.Context) {
		if err := s.St.DB.Ping(c); err != nil {
			c.JSON(503, gin.H{"ok": false})
			return
		}
		c.JSON(200, gin.H{"ok": true})
	})
	api.GET("/projects", s.listProjects)
	api.POST("/projects", s.submit)
	api.GET("/resolve", s.resolve)
	api.GET("/projects/:id", s.getProject)
	api.GET("/projects/:id/series", s.series)
	api.POST("/projects/:id/refresh", s.refresh)
	api.GET("/projects/:id/jobs", s.jobs)
	api.GET("/projects/:id/churn", s.churn)
	api.GET("/projects/:id/contributors", s.contributors)
	api.GET("/projects/:id/activity", s.activity)
	api.GET("/projects/:id/hotspots", s.hotspots)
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

// GET /api/projects/:id/churn?bucket=week&kinds=src,tests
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
	kinds := strings.Split(c.DefaultQuery("kinds", "src,tests,vendor,docs,other"), ",")
	ch, err := s.St.Churn(c, pid, bucket, kinds)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, ch)
}

// peopleFilter reads ?period=all|5y|1y|90d&series=&kinds=&bots=1
func peopleFilter(c *gin.Context) (store.PeopleFilter, bool) {
	f := store.PeopleFilter{
		Series: c.Query("series"),
		Kinds:  strings.Split(c.DefaultQuery("kinds", "src,tests,vendor,docs,other"), ","),
		Bots:   c.Query("bots") == "1",
		HideAI: c.Query("ai") == "0",
	}
	if f.Series == "all" {
		f.Series = ""
	}
	now := time.Now()
	switch c.DefaultQuery("period", "all") {
	case "all":
	case "5y":
		t := now.AddDate(-5, 0, 0)
		f.Since = &t
	case "1y":
		t := now.AddDate(-1, 0, 0)
		f.Since = &t
	case "90d":
		t := now.AddDate(0, 0, -90)
		f.Since = &t
	default:
		c.JSON(400, gin.H{"error": "period must be all, 5y, 1y or 90d"})
		return f, false
	}
	return f, true
}

func limitParam(c *gin.Context, def, max int) int {
	n, err := strconv.Atoi(c.Query("limit"))
	if err != nil || n <= 0 {
		return def
	}
	if n > max {
		return max
	}
	return n
}

func (s *Server) contributors(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, ok := peopleFilter(c)
	if !ok {
		return
	}
	r, err := s.St.Contributors(c, pid, f, c.DefaultQuery("sort", "commits"), limitParam(c, 25, 200))
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, r)
}

func (s *Server) activity(c *gin.Context) {
	pid, ok := id(c)
	if !ok {
		return
	}
	f, ok := peopleFilter(c)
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
	r, err := s.St.Activity(c, pid, bucket, f)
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
	f, ok := peopleFilter(c)
	if !ok {
		return
	}
	r, err := s.St.Hotspots(c, pid, f, limitParam(c, 25, 200))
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
	if pid, err := s.St.ProjectBySlug(c, repo.Slug()); err == nil {
		c.JSON(200, gin.H{"id": pid, "slug": repo.Slug(), "created": false})
		return
	}
	if !s.limits.allow(c.ClientIP(), s.Cfg.SubmitPerHour, time.Hour) {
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
	if strings.HasPrefix(c.Request.URL.Path, "/api/") {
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
		c.Header("Cache-Control", "no-cache")
		c.Data(200, "text/html; charset=utf-8", b)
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
