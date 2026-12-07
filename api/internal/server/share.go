package server

import (
	"bytes"
	"context"
	"fmt"
	"html"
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

// pageMeta is what search engines and link previews read; they do not run our JavaScript.
type pageMeta struct{ title, description, path, image string }

func (s *Server) metaFor(ctx context.Context, u *url.URL) pageMeta {
	m := pageMeta{
		title:       "histoloc · historical lines of code",
		description: "Lines of code for every release and every day of a repository's history, with churn, contributors and hotspots.",
		path:        u.EscapedPath(),
	}
	size := func(t *store.Timeline) string { return t.Name + " " + share.Comma(t.Latest.Code) }
	switch {
	case strings.HasPrefix(u.Path, "/p/"), strings.HasPrefix(u.Path, "/report/"):
		slug := strings.Trim(strings.TrimPrefix(strings.TrimPrefix(u.Path, "/report"), "/p"), "/")
		if t, err := s.St.Headline(ctx, slug); err == nil {
			m.title = fmt.Sprintf("%s: %s lines of code", t.Name, share.Comma(t.Latest.Code))
			m.description = fmt.Sprintf("How %s grew to %s lines of code in %s files: size over time, code churn, contributors and hotspots.",
				t.Name, share.Comma(t.Latest.Code), share.Comma(t.Latest.Files))
			// apps keep pictures by address for a long time: a new size is a new address
			m.image = fmt.Sprintf("/og/p/%s.png?v=%d", escapeSlug(t.Slug), t.Latest.Code)
			m.path = "/p/" + escapeSlug(t.Slug)
			if strings.HasPrefix(u.Path, "/report/") {
				m.path = "/report/" + escapeSlug(t.Slug)
				m.title = t.Name + ": code report"
			}
		}
	case u.Path == "/compare":
		var names, sizes []string
		q := url.Values{}
		var code int64
		for _, slug := range compareSlugs(u.Query()) {
			if t, err := s.St.Headline(ctx, slug); err == nil {
				names, sizes = append(names, t.Name), append(sizes, size(t))
				q.Add("p", t.Slug)
				code += t.Latest.Code
			}
		}
		m.title, m.description = "Compare projects · histoloc", "Compare the size of up to three projects over time."
		if len(names) > 0 {
			m.title = strings.Join(names, " vs ") + ": lines of code"
			m.description = "Lines of code today: " + strings.Join(sizes, ", ") + ". See how they grew."
			if u.Query().Get("from") == "start" {
				q.Set("from", "start")
			}
			m.path += "?" + q.Encode()
			m.image = fmt.Sprintf("/og/compare.png?%s&v=%d", q.Encode(), code)
		}
	}
	return m
}

func escapeSlug(slug string) string {
	segs := strings.Split(slug, "/")
	for i := range segs {
		segs[i] = url.PathEscape(segs[i])
	}
	return strings.Join(segs, "/")
}

// withMeta adds the tags to index.html. Absolute addresses are required, so links and pictures
// need PUBLIC_URL.
func (s *Server) withMeta(index []byte, m pageMeta) []byte {
	var b strings.Builder
	tag := func(attr, name, content string) {
		fmt.Fprintf(&b, "<meta %s=\"%s\" content=\"%s\" />\n", attr, name, html.EscapeString(content))
	}
	fmt.Fprintf(&b, "<title>%s</title>\n", html.EscapeString(m.title))
	tag("name", "description", m.description)
	tag("property", "og:type", "website")
	tag("property", "og:site_name", "histoloc")
	tag("property", "og:title", m.title)
	tag("property", "og:description", m.description)
	if s.Cfg.PublicURL != "" {
		tag("property", "og:url", s.Cfg.PublicURL+m.path)
		if m.image != "" {
			tag("property", "og:image", s.Cfg.PublicURL+m.image)
			tag("property", "og:image:width", fmt.Sprint(share.W))
			tag("property", "og:image:height", fmt.Sprint(share.H))
			tag("property", "og:image:alt", m.title)
			tag("name", "twitter:card", "summary_large_image")
		}
	}
	return bytes.Replace(index, []byte("</head>"), []byte(b.String()+"</head>"), 1)
}
