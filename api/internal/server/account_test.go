package server

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"os"
	"strings"
	"testing"
	"testing/fstest"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/auth"
	"histoloc/api/internal/store"
)

func TestLocalPath(t *testing.T) {
	for in, want := range map[string]string{
		"/p/x?a=1": "/p/x?a=1", "": "/", "//evil.example": "/", "https://evil.example": "/", "/\\evil.example": "/",
		"evil": "/", "/auth/github/login": "/", "/a\r\nSet-Cookie: x": "/", "javascript:alert(1)": "/",
	} {
		if got := localPath(in); got != want {
			t.Errorf("%q: got %q", in, got)
		}
	}
}

// fakeProvider plays GitHub or GitLab: it signs in whoever "who" is and checks PKCE.
type fakeProvider struct {
	who       map[string]any
	challenge map[string]string
}

func (f *fakeProvider) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	switch r.URL.Path {
	case "/authorize":
		q := r.URL.Query()
		code := fmt.Sprint("code", len(f.challenge))
		f.challenge[code] = q.Get("code_challenge")
		http.Redirect(w, r, q.Get("redirect_uri")+"?"+url.Values{"code": {code}, "state": {q.Get("state")}}.Encode(), 302)
	case "/token":
		_ = r.ParseForm()
		sum := sha256.Sum256([]byte(r.Form.Get("code_verifier")))
		if r.Form.Get("client_secret") != "secret" || f.challenge[r.Form.Get("code")] != base64.RawURLEncoding.EncodeToString(sum[:]) {
			_, _ = io.WriteString(w, `{"error":"bad_verification_code"}`)
			return
		}
		_, _ = io.WriteString(w, `{"access_token":"tok"}`)
	case "/user":
		if r.Header.Get("Authorization") != "Bearer tok" {
			w.WriteHeader(401)
			return
		}
		_ = json.NewEncoder(w).Encode(f.who)
	}
}

func testStore(t *testing.T) *store.Store {
	base := os.Getenv("TEST_DATABASE_URL")
	if base == "" {
		t.Skip("needs TEST_DATABASE_URL (make test-db)")
	}
	ctx := context.Background()
	admin, err := pgx.Connect(ctx, base)
	if err != nil {
		t.Fatal(err)
	}
	name := fmt.Sprintf("histoloc_go_%d", time.Now().UnixNano())
	if _, err := admin.Exec(ctx, "CREATE DATABASE "+name); err != nil {
		t.Fatal(err)
	}
	u, _ := url.Parse(base)
	u.Path = "/" + name
	st, err := store.Open(ctx, u.String())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		st.DB.Close()
		_, _ = admin.Exec(ctx, "DROP DATABASE "+name)
		_ = admin.Close(ctx)
	})
	if err := st.Migrate(ctx, "../../../db/migrations"); err != nil {
		t.Fatal(err)
	}
	return st
}

func TestAccounts(t *testing.T) {
	st := testStore(t)
	gin.SetMode(gin.TestMode)
	fake := &fakeProvider{challenge: map[string]string{}}
	prov := httptest.NewServer(fake)
	defer prov.Close()
	mk := func(name string) *auth.Provider {
		return &auth.Provider{Name: name, ClientID: "id", ClientSecret: "secret", AuthorizeURL: prov.URL + "/authorize", TokenURL: prov.URL + "/token", UserURL: prov.URL + "/user"}
	}
	index := `<html><script>boot()</script></html>`
	srv := New(st, Config{SubmitPerHour: 5, Providers: []*auth.Provider{mk("github"), mk("gitlab")}}, fstest.MapFS{"index.html": {Data: []byte(index)}})
	ts := httptest.NewUnstartedServer(nil)
	ts.Start()
	defer ts.Close()
	srv.Cfg.PublicURL = ts.URL
	ts.Config.Handler = srv.Router()

	browser := func() *http.Client { j, _ := cookiejar.New(nil); return &http.Client{Jar: j} }
	do := func(c *http.Client, method, path, body string, hdr ...string) (int, map[string]any, *http.Response) {
		t.Helper()
		req, _ := http.NewRequest(method, ts.URL+path, strings.NewReader(body))
		for i := 0; i+1 < len(hdr); i += 2 {
			req.Header.Set(hdr[i], hdr[i+1])
		}
		resp, err := c.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		var m map[string]any
		_ = json.NewDecoder(resp.Body).Decode(&m)
		return resp.StatusCode, m, resp
	}
	landed := func(r *http.Response) string { return r.Request.URL.RequestURI() }
	me := func(c *http.Client) any { _, m, _ := do(c, "GET", "/api/session", ""); return m["user"] }
	ann := map[string]any{"id": 7, "login": "Ann", "name": "Ann A", "avatar_url": "https://x.example/a.png"}
	annLab := map[string]any{"id": 99, "username": "ann.lab", "name": "", "avatar_url": nil}
	bob := map[string]any{"id": 8, "login": "bob", "name": nil, "avatar_url": "javascript:alert(1)"}

	// nobody signed in: reading works, adding a repository does not
	a := browser()
	if me(a) != nil {
		t.Fatal("signed in without signing in")
	}
	if code, m, _ := do(a, "POST", "/api/projects", `{"url":"https://codeberg.org/o/r"}`); code != 401 || m["login"] != true {
		t.Fatalf("anonymous submit: %d %v", code, m)
	}

	// sign in, return to the page we came from, never to another site
	fake.who = ann
	if _, _, r := do(a, "GET", "/auth/github/login?next=/p/x", ""); landed(r) != "/p/x" {
		t.Fatalf("landed on %s", landed(r))
	}
	if _, _, r := do(browser(), "GET", "/auth/github/login?next=//evil.example/", ""); r.Request.URL.Host != strings.TrimPrefix(ts.URL, "http://") {
		t.Fatalf("open redirect to %s", r.Request.URL)
	}
	if u := me(a).(map[string]any); u["name"] != "Ann A" || u["avatar_url"] != "https://x.example/a.png" {
		t.Fatalf("user %v", u)
	}

	// submitting puts the project on the public profile; the profile shows no private data
	code, m, _ := do(a, "POST", "/api/projects", `{"url":"https://codeberg.org/o/r"}`)
	if code != 201 {
		t.Fatalf("submit: %d %v", code, m)
	}
	pid := m["id"].(float64)
	code, m, _ = do(browser(), "GET", "/api/users/github/ann", "")
	if ps := m["projects"].([]any); code != 200 || len(ps) != 1 || m["me"] != false || ps[0].(map[string]any)["slug"] != "codeberg.org/o/r" {
		t.Fatalf("profile: %d %v", code, m)
	}

	// connecting GitLab gives one user with two accounts
	fake.who = annLab
	do(a, "GET", "/auth/gitlab/login?link=1&next=/", "")
	if ids := me(a).(map[string]any)["identities"].([]any); len(ids) != 2 {
		t.Fatalf("identities %v", ids)
	}
	if _, m, _ := do(a, "GET", "/api/users/gitlab/ann.lab", ""); m["me"] != true {
		t.Fatal("GitLab login leads to another user")
	}
	// an account of somebody else cannot be taken over, nor can a second GitHub account be added
	fake.who = bob
	b := browser()
	do(b, "GET", "/auth/github/login", "")
	if u := me(b).(map[string]any); u["name"] != "bob" || u["avatar_url"] != "" {
		t.Fatalf("bob: %v", u)
	}
	if _, _, r := do(a, "GET", "/auth/github/login?link=1", ""); landed(r) != "/login?error=other_user" {
		t.Fatalf("landed on %s", landed(r))
	}
	fake.who = map[string]any{"id": 1234, "login": "ann2"}
	if _, _, r := do(a, "GET", "/auth/github/login?link=1", ""); landed(r) != "/login?error=second_account" {
		t.Fatalf("landed on %s", landed(r))
	}

	// callback without our cookie (login CSRF), with a wrong state, or denied by the person
	if _, _, r := do(browser(), "GET", "/auth/github/callback?code=code0&state=x", ""); landed(r) != "/login?error=expired" {
		t.Fatalf("landed on %s", landed(r))
	}
	if code, _, _ := do(a, "GET", "/auth/nope/login", ""); code != 200 { // ends on the login page
		t.Fatalf("unknown provider: %d", code)
	}

	// another website cannot act for a signed-in visitor
	for _, h := range [][]string{{"Sec-Fetch-Site", "cross-site"}, {"Origin", "https://evil.example"}, {"Sec-Fetch-Site", "same-site"}} {
		if code, _, _ := do(a, "DELETE", "/api/me", "", h...); code != 403 {
			t.Fatalf("%v: %d", h, code)
		}
	}

	// everyone removes only their own entries
	do(b, "DELETE", fmt.Sprintf("/api/me/submissions/%.0f", pid), "")
	if _, m, _ := do(a, "GET", "/api/users/github/ann", ""); len(m["projects"].([]any)) != 1 {
		t.Fatal("bob removed ann's entry")
	}
	if code, _, _ := do(browser(), "DELETE", fmt.Sprintf("/api/me/submissions/%.0f", pid), ""); code != 401 {
		t.Fatalf("anonymous removal: %d", code)
	}
	do(a, "DELETE", fmt.Sprintf("/api/me/submissions/%.0f", pid), "", "Origin", ts.URL)
	if _, m, _ := do(a, "GET", "/api/users/github/ann", ""); len(m["projects"].([]any)) != 0 {
		t.Fatal("entry not removed")
	}

	// a renamed account keeps its user; a copied cookie is worthless after signing out
	fake.who = map[string]any{"id": 8, "login": "robert", "name": "Robert"}
	do(b, "GET", "/auth/github/login", "")
	if code, _, _ := do(b, "GET", "/api/users/github/bob", ""); code != 404 {
		t.Fatal("old login still resolves")
	}
	u, _ := url.Parse(ts.URL)
	stolen := browser()
	stolen.Jar.SetCookies(u, b.Jar.Cookies(u))
	if me(stolen) == nil {
		t.Fatal("test setup: cookie not copied")
	}
	do(b, "POST", "/auth/logout", "")
	if me(b) != nil || me(stolen) != nil {
		t.Fatal("session survives signing out")
	}

	// deleting the account removes the person, not the project
	if code, _, _ := do(a, "DELETE", "/api/me", ""); code != 200 || me(a) != nil {
		t.Fatalf("delete: %d", code)
	}
	if code, _, _ := do(a, "GET", "/api/users/github/ann", ""); code != 404 {
		t.Fatal("profile survives deletion")
	}
	if code, _, _ := do(a, "GET", "/api/resolve?slug=codeberg.org/o/r", ""); code != 200 {
		t.Fatal("project deleted with its submitter")
	}

	// the page may run its own inline script and no other
	_, _, r := do(a, "GET", "/", "")
	sum := sha256.Sum256([]byte("boot()"))
	if csp := r.Header.Get("Content-Security-Policy"); !strings.Contains(csp, "'sha256-"+base64.StdEncoding.EncodeToString(sum[:])+"'") ||
		!strings.Contains(csp, "frame-ancestors 'none'") || !strings.Contains(csp, "script-src 'self' https://static.cloudflareinsights.com 'sha256-") ||
		strings.Contains(csp, "script-src 'self' 'unsafe-inline'") {
		t.Fatalf("CSP %q", csp)
	}
}

func TestClientIPIsNotForged(t *testing.T) {
	gin.SetMode(gin.TestMode)
	ip := func(proxies []string) string {
		srv := New(&store.Store{}, Config{TrustedProxies: proxies}, fstest.MapFS{})
		r := srv.Router()
		var got string
		r.GET("/ip", func(c *gin.Context) { got = c.ClientIP() })
		req := httptest.NewRequest("GET", "/ip", nil)
		req.RemoteAddr = "172.18.0.1:5000"
		req.Header.Set("X-Forwarded-For", "6.6.6.6, 203.0.113.9") // first entry invented by the client
		r.ServeHTTP(httptest.NewRecorder(), req)
		return got
	}
	if got := ip(nil); got != "172.18.0.1" {
		t.Errorf("untrusted: %s", got)
	}
	if got := ip([]string{"172.16.0.0/12"}); got != "203.0.113.9" {
		t.Errorf("behind proxy: %s", got)
	}
}

func TestPlainHTTPIsRedirected(t *testing.T) {
	gin.SetMode(gin.TestMode)
	srv := New(&store.Store{}, Config{PublicURL: "https://h.example"}, fstest.MapFS{"index.html": {Data: []byte("x")}})
	r := srv.Router()
	for _, c := range []struct{ host, proto, want string }{
		{"h.example", "http", "https://h.example/p/x?a=1"}, {"h.example", "https", ""}, {"h.example", "", ""}, {"evil.example", "http", ""},
	} {
		req := httptest.NewRequest("GET", "/p/x?a=1", nil)
		req.Host = c.host
		req.Header.Set("X-Forwarded-Proto", c.proto)
		w := httptest.NewRecorder()
		r.ServeHTTP(w, req)
		if got := w.Header().Get("Location"); got != c.want {
			t.Errorf("%v: %q", c, got)
		}
	}
}

func TestSharing(t *testing.T) {
	st := testStore(t)
	gin.SetMode(gin.TestMode)
	ctx := context.Background()
	for _, q := range []string{
		`UPDATE projects SET name = '<b>"Lara" & co</b>' WHERE slug = 'laravel'`,
		`INSERT INTO snapshots (source_id, kind, ref_name, commit_sha, committed_at, status)
		 SELECT id, 'daily', d::text, '\\x01', d, 'done' FROM sources, generate_series(now() - interval '60 days', now() - interval '1 day', interval '1 day') d WHERE series = 'framework'`,
		`INSERT INTO snapshots (source_id, kind, ref_name, commit_sha, committed_at, status) SELECT id, 'head', 'HEAD', '\\x02', now(), 'done' FROM sources WHERE series = 'framework'`,
		`INSERT INTO snapshot_stats SELECT id, 'x', 'src', 'PHP', 10, CASE kind WHEN 'head' THEN 220000 ELSE 200000 END, 5, 5 FROM snapshots`,
	} {
		if _, err := st.DB.Exec(ctx, strings.ReplaceAll(q, `\\\\x`, `\\x`)); err != nil {
			t.Fatal(err, q)
		}
	}
	srv := New(st, Config{PublicURL: "https://h.example"}, fstest.MapFS{"index.html": {Data: []byte("<html><head></head></html>")}})
	r := srv.Router()
	get := func(path string) (int, string, http.Header) {
		w := httptest.NewRecorder()
		r.ServeHTTP(w, httptest.NewRequest("GET", path, nil))
		return w.Code, w.Body.String(), w.Header()
	}

	for path, want := range map[string]string{
		"/badge/laravel.svg": ">220K<", "/badge/laravel.svg?metric=lines": ">220K<", "/badge/laravel.svg?metric=growth": ">+10%<",
		"/badge/no/such/repo.svg": ">unknown<",
	} {
		if code, body, h := get(path); code != 200 || !strings.Contains(body, want) || h.Get("Content-Type") != "image/svg+xml; charset=utf-8" || h.Get("Cache-Control") == "" {
			t.Errorf("%s: %d %s", path, code, body)
		}
	}
	for path, want := range map[string]int{"/og/p/laravel.png": 200, "/og/compare.png?p=laravel&p=chromium&p=nope": 200, "/og/p/nope.png": 404, "/og/compare.png": 404} {
		if code, body, _ := get(path); code != want || code == 200 && !strings.HasPrefix(body, "\x89PNG") {
			t.Errorf("%s: %d", path, code)
		}
	}

	// names are other people's text
	_, page, _ := get("/p/laravel")
	if strings.Contains(page, "<b>") || !strings.Contains(page, `<title>&lt;b&gt;&#34;Lara&#34; &amp; co&lt;/b&gt;: 220,000 lines of code</title>`) ||
		!strings.Contains(page, `content="https://h.example/og/p/laravel.png?v=220000"`) {
		t.Errorf("project page: %s", page)
	}
	_, page, _ = get(`/compare?p=laravel&p=chromium&p="><script>&from=start`)
	if strings.Contains(page, "<script>") || !strings.Contains(page, "vs Chromium: lines of code") ||
		!strings.Contains(page, `content="https://h.example/og/compare.png?from=start&amp;p=laravel&amp;p=chromium&amp;v=`) {
		t.Errorf("compare page: %s", page)
	}
	// written as on GitHub, with capitals: the same project and the same picture
	if _, page, _ = get("/p/Laravel"); !strings.Contains(page, `content="https://h.example/og/p/laravel.png?v=220000"`) ||
		!strings.Contains(page, `property="og:url" content="https://h.example/p/laravel"`) {
		t.Errorf("project page with capitals: %s", page)
	}
	if code, _, _ := get("/api/resolve?slug=Laravel"); code != 200 {
		t.Errorf("resolve with capitals: %d", code)
	}
	if _, page, _ = get("/p/nope"); strings.Contains(page, "og:image\"") {
		t.Error("picture for an unknown project")
	}
}

func TestSavedResultsInTheDatabase(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	if r, err := st.LoadResult(ctx, "nope"); r != nil || err != nil {
		t.Fatal(r, err)
	}
	for i := range 5 {
		r := store.SavedResult{Key: fmt.Sprint("k", i), Project: 1, Type: "hotspots", Body: []byte("[]"), Stamp: "s", Build: "b", ComputedAt: time.Now().Add(-time.Duration(i) * 24 * time.Hour)}
		if err := st.SaveResult(ctx, r); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.SaveResult(ctx, store.SavedResult{Key: "k0", Project: 1, Type: "hotspots", Body: []byte("[1]"), Stamp: "s2", Build: "b", ComputedAt: time.Now()}); err != nil {
		t.Fatal(err)
	}
	if r, err := st.LoadResult(ctx, "k0"); err != nil || r.Stamp != "s2" || string(r.Body) != "[1]" {
		t.Fatal(r, err)
	}
	if err := st.PruneResults(ctx, 84*time.Hour, 2); err != nil { // k4 is too old, then the two newest stay
		t.Fatal(err)
	}
	var left string
	if err := st.DB.QueryRow(ctx, "SELECT string_agg(key, ',' ORDER BY key) FROM cached_results").Scan(&left); err != nil || left != "k0,k1" {
		t.Fatal(left, err)
	}
}

func TestRiskReport(t *testing.T) {
	st := testStore(t)
	ctx := context.Background()
	exec := func(q string, args ...any) {
		t.Helper()
		if _, err := st.DB.Exec(ctx, q, args...); err != nil {
			t.Fatal(err)
		}
	}
	var pid, sid int64
	if err := st.DB.QueryRow(ctx, `SELECT p.id, s.id FROM projects p JOIN sources s ON s.project_id = p.id WHERE p.slug = 'laravel-skeleton'`).Scan(&pid, &sid); err != nil {
		t.Fatal(err)
	}
	n := 0
	commit := func(daysAgo int, author, co, component, kind string, lines int) {
		t.Helper()
		n++
		cos := []string{}
		if co != "" {
			cos = append(cos, co)
		}
		var id int64
		if err := st.DB.QueryRow(ctx, `INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, committed_at, status, author_key, author_name, author_bot, coauthor_keys, coauthor_names)
			VALUES ($1, 'commit', $2, '\x', now() - make_interval(days => $3), 'done', $4, $5, $6, $7, $8) RETURNING id`,
			sid, []byte(fmt.Sprint(n)), daysAgo, author, "Name of "+author, strings.HasPrefix(author, "bot:"), cos, cos).Scan(&id); err != nil {
			t.Fatal(err)
		}
		exec(`INSERT INTO churn_stats VALUES ($1, $2, $3, 'PHP', 0, 0, 1, 0, $4, 0, 0, 0, 0)`, id, component, kind, lines)
	}
	commit(400, "n:ann", "", "core", "src", 900)
	commit(10, "n:ann", "", "core", "tests", 50)
	commit(5, "n:bob", "", "core", "src", 50)
	commit(3, "n:bob", "", "web", "src", 300000) // one import: 1000 lines count
	commit(2, "n:ann", "", "web", "src", 900)
	commit(2, "n:cleo", "", "web", "src", 900)
	commit(1, "ai:amp", "n:bob", "jobs", "src", 500) // bob's work
	commit(1, "ai:amp", "", "robot", "src", 500)
	commit(1, "bot:x", "", "core", "src", 1000)    // left out
	commit(1, "n:bob", "", "core", "vendor", 1000) // left out
	commit(1, "n:bob", "", "tiny", "src", 10)
	commit(900, "n:old", "", "core", "src", 1000) // before the period

	r, err := st.RiskReport(ctx, pid)
	if err != nil {
		t.Fatal(err)
	}
	got := map[string]string{}
	for _, c := range r.Components {
		got[c.Component] = fmt.Sprintf("%d lines, %d people, half %d, top %s %d", c.Lines, c.People, c.Half, c.Top[0].Name, c.Top[0].Lines)
	}
	for c, want := range map[string]string{
		"core":  "1000 lines, 2 people, half 1, top Name of n:ann 950",
		"web":   "2800 lines, 3 people, half 2, top Name of n:bob 1000",
		"jobs":  "500 lines, 1 people, half 1, top Name of n:bob 500",
		"robot": "500 lines, 0 people, half 1, top AI agent, no person named 500",
	} {
		if got[c] != want {
			t.Errorf("%s: %s, want %s", c, got[c], want)
		}
	}
	if len(r.Components) != 4 || r.Small != 1 || r.People != 3 || r.Half != 2 {
		t.Errorf("%d components, %d small, %d people, half %d", len(r.Components), r.Small, r.People, r.Half)
	}
	// nothing analysed yet
	if r, err := st.RiskReport(ctx, pid+1); err != nil || r.Since != nil || r.Components == nil {
		t.Errorf("empty project: %+v, %v", r, err)
	}
}
