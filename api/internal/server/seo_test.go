package server

import (
	"context"
	"encoding/json"
	"net/http/httptest"
	"net/url"
	"regexp"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/gin-gonic/gin"

	"histoloc/api/internal/store"
)

func TestPageForReadersWithoutJavaScript(t *testing.T) {
	shell := []byte("<html><head></head><body><!--seo--><div></div></body></html>")
	srv := New(&store.Store{}, Config{PublicURL: "https://h.example"}, fstest.MapFS{"index.html": {Data: shell}})
	u, _ := url.Parse("/ai")
	page := string(srv.withMeta(shell, srv.metaFor(context.Background(), u)))
	for _, want := range []string{
		`<link rel="canonical" href="https://h.example/ai" />`,
		`name="robots" content="index, follow`,
		`<div id="seo"><article>`, `<h1>AI tools across tracked projects</h1>`,
		`name="twitter:card" content="summary"`,
	} {
		if !strings.Contains(page, want) {
			t.Errorf("missing %s in %s", want, page)
		}
	}
	m := regexp.MustCompile(`<script type="application/ld\+json">(.*?)</script>`).FindStringSubmatch(page)
	if m == nil {
		t.Fatal("no JSON-LD")
	}
	var ld struct {
		Context string           `json:"@context"`
		Graph   []map[string]any `json:"@graph"`
	}
	if err := json.Unmarshal([]byte(m[1]), &ld); err != nil || ld.Context != "https://schema.org" {
		t.Fatalf("JSON-LD: %v %s", err, m[1])
	}
	types := map[string]bool{}
	for _, n := range ld.Graph {
		types[n["@type"].(string)] = true
	}
	for _, want := range []string{"WebSite", "Organization", "WebPage", "BreadcrumbList"} {
		if !types[want] {
			t.Errorf("no %s in %v", want, types)
		}
	}

	// personal pages stay out of search results and carry no structured data
	u, _ = url.Parse("/login")
	page = string(srv.withMeta(shell, srv.metaFor(context.Background(), u)))
	if !strings.Contains(page, `content="noindex, follow"`) || strings.Contains(page, "ld+json") || strings.Contains(page, "canonical") {
		t.Errorf("login: %s", page)
	}

	gin.SetMode(gin.TestMode)
	w := httptest.NewRecorder()
	srv.Router().ServeHTTP(w, httptest.NewRequest("GET", "/robots.txt", nil))
	if w.Code != 200 || !strings.Contains(w.Body.String(), "Sitemap: https://h.example/sitemap.xml") || strings.Contains(w.Body.String(), "Disallow: /api/") {
		t.Errorf("robots.txt: %d %s", w.Code, w.Body.String())
	}
}

func TestMarkdownTextStaysInItsLine(t *testing.T) {
	if got := mdText("a [link](x)\n# heading"); got != "a (link)(x) # heading" {
		t.Errorf("%q", got)
	}
}

func TestBlurbNamesTheRepository(t *testing.T) {
	if got := blurb("swift", "github.com/swiftlang/swift", " "); !strings.HasPrefix(got, "swift (swiftlang/swift on GitHub): its source code") {
		t.Errorf("%q", got)
	}
	if got := blurb("x", "github.com/a/x", "Own  words\n"); got != "Own words" {
		t.Errorf("%q", got)
	}
}
