package server

import (
	"context"
	"fmt"
	"net/url"
	"strings"
	"time"

	"github.com/gin-gonic/gin"

	"histoloc/api/internal/share"
	"histoloc/api/internal/store"
)

// timeline goes through the cache like the other statistics that are slow for large projects.
func (s *Server) timelineResult(ctx context.Context, slug string) (*store.Timeline, error) {
	h, err := s.St.Headline(ctx, slug) // also keeps unknown names out of the cache
	if err != nil {
		return nil, err
	}
	r, err := s.cache.get(ctx, h.ID, fmt.Sprintf("timeline|%d", h.ID), func(ctx context.Context) (any, error) { return s.St.Timeline(ctx, slug) })
	if err != nil {
		return nil, err
	}
	t := *r.(*store.Timeline)
	t.Latest, t.Name, t.Description = h.Latest, h.Name, h.Description
	return &t, nil
}

// GET /api/timeline?slug=github.com/o/r
func (s *Server) timeline(c *gin.Context) {
	t, err := s.timelineResult(c.Request.Context(), strings.Trim(c.Query("slug"), "/"))
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, t)
}

// GET /badge/<slug>.svg?metric=code|lines|growth|ai|tests|survival
func (s *Server) badge(c *gin.Context) {
	slug, ok := strings.CutSuffix(strings.Trim(c.Param("slug"), "/"), ".svg")
	if !ok {
		c.JSON(404, gin.H{"error": "not found"})
		return
	}
	label, value, maxAge := "lines of code", "unknown", 300
	t, err := s.St.Headline(c, slug)
	if err == nil {
		maxAge = 3600
		switch c.Query("metric") {
		case "lines":
			label, value = "total lines", share.Short(t.Latest.Code+t.Latest.Comment+t.Latest.Blank+t.Latest.Text)
		case "growth":
			label, value = "code in 30 days", "new"
			if t, err = s.timelineResult(c.Request.Context(), slug); err == nil {
				if g, ok := t.Growth(30 * 24 * time.Hour); ok {
					value = share.Percent(g)
				}
			}
		case "ai": // same filter as the page, so it comes from the same cached result
			label = "commits crediting AI"
			var r *store.AIReport
			if r, err = s.aiResult(c.Request.Context(), t.ID, store.PeopleFilter{Kinds: []string{"src", "tests"}}, "month"); err == nil && r.Commits > 0 {
				value = fmt.Sprintf("%.0f%%", 100*float64(r.AICommits)/float64(r.Commits))
			}
		case "tests":
			label = "test share"
			if t, err = s.timelineResult(c.Request.Context(), slug); err == nil && len(t.Points) > 0 {
				last := t.Points[len(t.Points)-1]
				if tot := last.Src + last.Tests; tot > 0 {
					value = fmt.Sprintf("%.0f%%", 100*float64(last.Tests)/float64(tot))
				}
			}
		case "survival":
			label = "90d code survival"
			if lr, err := s.lifeResult(c.Request.Context(), t.ID); err == nil {
				if r, ok := lr.(*store.LifeReport); ok && len(r.Alive) > 2 && r.Alive[2] != nil {
					value = fmt.Sprintf("%.0f%%", 100**r.Alive[2])
				}
			}
		default:
			value = share.Short(t.Latest.Code)
		}
	}
	// also for unknown repositories: an image proxy would show a broken picture for an error status
	c.Header("Cache-Control", fmt.Sprintf("public, max-age=%d", maxAge))
	c.Data(200, "image/svg+xml; charset=utf-8", share.Badge(label, value))
}

func (s *Server) site() string {
	if u, err := url.Parse(s.Cfg.PublicURL); err == nil && u.Host != "" {
		return u.Host
	}
	return "histoloc"
}

// card draws the preview of up to three projects; unknown ones are left out.
func (s *Server) card(c *gin.Context, slugs []string, fromStart bool) {
	var ts []*store.Timeline
	for _, slug := range slugs {
		if t, err := s.timelineResult(c.Request.Context(), slug); err == nil {
			ts = append(ts, t)
		}
	}
	if len(ts) == 0 {
		c.JSON(404, gin.H{"error": "not found"})
		return
	}
	b, err := share.Card(ts, s.site(), fromStart)
	if err != nil {
		fail(c, err)
		return
	}
	c.Header("Cache-Control", "public, max-age=3600")
	c.Data(200, "image/png", b)
}

// GET /og/p/<slug>.png
func (s *Server) projectCard(c *gin.Context) {
	slug, ok := strings.CutSuffix(strings.Trim(c.Param("slug"), "/"), ".png")
	if !ok {
		c.JSON(404, gin.H{"error": "not found"})
		return
	}
	s.card(c, []string{slug}, false)
}

// GET /og/compare.png?p=<slug>&p=<slug>&from=start
func (s *Server) compareCard(c *gin.Context) {
	s.card(c, compareSlugs(c.Request.URL.Query()), c.Query("from") == "start")
}

// compareSlugs: the first three different projects of a comparison link.
func compareSlugs(q url.Values) []string {
	var out []string
	seen := map[string]bool{}
	for _, p := range q["p"] {
		if p = strings.Trim(p, "/"); p != "" && !seen[p] && len(out) < share.MaxSeries {
			seen[p] = true
			out = append(out, p)
		}
	}
	return out
}

func escapeSlug(slug string) string {
	segs := strings.Split(slug, "/")
	for i := range segs {
		segs[i] = url.PathEscape(segs[i])
	}
	return strings.Join(segs, "/")
}
