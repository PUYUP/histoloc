package server

import (
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io/fs"
	"log"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/auth"
	"histoloc/api/internal/store"
)

// ---------------------------------------------------------------- cookies

func (s *Server) secure() bool { return strings.HasPrefix(s.Cfg.PublicURL, "https://") }

// cookieName: browsers accept __Host- cookies only over HTTPS and for this exact host.
func (s *Server) cookieName(n string) string {
	if s.secure() {
		return "__Host-" + n
	}
	return n
}

func (s *Server) setCookie(c *gin.Context, name, value string, ttl time.Duration) {
	maxAge := int(ttl.Seconds())
	if value == "" {
		maxAge = -1
	}
	http.SetCookie(c.Writer, &http.Cookie{
		Name: s.cookieName(name), Value: value, Path: "/", MaxAge: maxAge,
		HttpOnly: true, Secure: s.secure(), SameSite: http.SameSiteLaxMode,
	})
}

const (
	sessionCookie = "histoloc_session"
	flowCookie    = "histoloc_signin"
	flowTTL       = 10 * time.Minute
)

// user returns the signed-in user, 0 when there is none.
func (s *Server) user(c *gin.Context) (int64, error) {
	token, err := c.Cookie(s.cookieName(sessionCookie))
	if err != nil || token == "" {
		return 0, nil
	}
	id, renewed, err := s.St.SessionUser(c, token)
	if errors.Is(err, pgx.ErrNoRows) {
		return 0, nil
	}
	if renewed {
		s.setCookie(c, sessionCookie, token, store.SessionTTL)
	}
	return id, err
}

// requireUser answers 401 when nobody is signed in.
func (s *Server) requireUser(c *gin.Context) (int64, bool) {
	uid, err := s.user(c)
	if err != nil {
		fail(c, err)
		return 0, false
	}
	if uid == 0 {
		c.JSON(401, gin.H{"error": "sign in first"})
		return 0, false
	}
	return uid, true
}

// ---------------------------------------------------------------- sign in

// signInFlow is what the browser keeps while it is at GitHub or GitLab.
type signInFlow struct {
	Provider string `json:"p"`
	State    string `json:"s"`
	Verifier string `json:"v"`
	Next     string `json:"n"`
	Link     bool   `json:"l"`
}

// localPath keeps redirects on this site.
func localPath(p string) string {
	u, err := url.Parse(p)
	if err != nil || !strings.HasPrefix(p, "/") || strings.HasPrefix(p, "//") || strings.ContainsAny(p, "\\\r\n\t") ||
		u.Host != "" || u.Scheme != "" || len(p) > 500 || strings.HasPrefix(p, "/auth/") {
		return "/"
	}
	return p
}

func (s *Server) provider(name string) *auth.Provider {
	for _, p := range s.Cfg.Providers {
		if p.Name == name {
			return p
		}
	}
	return nil
}

func (s *Server) callbackURL(p *auth.Provider) string {
	return s.Cfg.PublicURL + "/auth/" + p.Name + "/callback"
}

// GET /auth/:provider/login?next=/path&link=1
func (s *Server) signIn(c *gin.Context) {
	p := s.provider(c.Param("provider"))
	if p == nil {
		c.Redirect(302, "/login?error=unavailable")
		return
	}
	// opened under another address (LAN, IP): the callback would not see our cookie there
	if pub, err := url.Parse(s.Cfg.PublicURL); err == nil && !strings.EqualFold(pub.Host, c.Request.Host) {
		c.Redirect(302, s.Cfg.PublicURL+c.Request.URL.RequestURI())
		return
	}
	if !s.limits.allow("signin:"+c.ClientIP(), 60, time.Hour) {
		c.Redirect(302, "/login?error=limit")
		return
	}
	f := signInFlow{Provider: p.Name, State: auth.Random(), Verifier: auth.Random(), Next: localPath(c.Query("next")), Link: c.Query("link") == "1"}
	b, _ := json.Marshal(f)
	s.setCookie(c, flowCookie, base64.RawURLEncoding.EncodeToString(b), flowTTL)
	c.Header("Cache-Control", "no-store")
	c.Redirect(302, p.LoginURL(s.callbackURL(p), f.State, f.Verifier))
}

// GET /auth/:provider/callback?code=&state=
func (s *Server) callback(c *gin.Context) {
	c.Header("Cache-Control", "no-store")
	back := func(reason string) { c.Redirect(302, "/login?error="+reason) }
	raw, _ := c.Cookie(s.cookieName(flowCookie))
	s.setCookie(c, flowCookie, "", 0) // one attempt per flow
	var f signInFlow
	b, err := base64.RawURLEncoding.DecodeString(raw)
	if err != nil || json.Unmarshal(b, &f) != nil || f.State == "" || f.Provider != c.Param("provider") ||
		subtle.ConstantTimeCompare([]byte(f.State), []byte(c.Query("state"))) != 1 {
		back("expired")
		return
	}
	p := s.provider(f.Provider)
	if p == nil {
		back("unavailable")
		return
	}
	if c.Query("error") != "" || c.Query("code") == "" {
		back("denied")
		return
	}
	prof, err := p.Exchange(c.Request.Context(), c.Query("code"), s.callbackURL(p), f.Verifier)
	if err != nil {
		log.Printf("sign-in with %s: %v", p.Name, err)
		back("failed")
		return
	}
	current, err := s.user(c)
	if err != nil {
		fail(c, err)
		return
	}
	var linkTo *int64
	if f.Link {
		if current == 0 {
			back("expired")
			return
		}
		linkTo = &current
	}
	uid, err := s.St.SignIn(c, p.Name, prof, linkTo)
	switch {
	case errors.Is(err, store.ErrOtherUser):
		back("other_user")
		return
	case errors.Is(err, store.ErrSecondAccount):
		back("second_account")
		return
	case err != nil:
		fail(c, err)
		return
	}
	if linkTo == nil {
		// a fresh session for every sign-in; the previous one in this browser ends
		if old, _ := c.Cookie(s.cookieName(sessionCookie)); old != "" {
			_ = s.St.DeleteSession(c, old)
		}
		token, err := s.St.CreateSession(c, uid)
		if err != nil {
			fail(c, err)
			return
		}
		s.setCookie(c, sessionCookie, token, store.SessionTTL)
	}
	c.Redirect(302, localPath(f.Next))
}

// POST /auth/logout
func (s *Server) signOut(c *gin.Context) {
	if token, _ := c.Cookie(s.cookieName(sessionCookie)); token != "" {
		if err := s.St.DeleteSession(c, token); err != nil {
			fail(c, err)
			return
		}
	}
	s.setCookie(c, sessionCookie, "", 0)
	c.JSON(200, gin.H{"ok": true})
}

// ---------------------------------------------------------------- session and profile

// GET /api/session: who am I, and how can one sign in here
func (s *Server) session(c *gin.Context) {
	c.Header("Cache-Control", "no-store")
	names := []string{}
	for _, p := range s.Cfg.Providers {
		names = append(names, p.Name)
	}
	out := gin.H{"user": nil, "providers": names, "submit_needs_login": s.submitNeedsLogin()}
	uid, err := s.user(c)
	if err != nil {
		fail(c, err)
		return
	}
	if uid != 0 {
		u, err := s.St.GetUser(c, uid)
		if err != nil {
			fail(c, err)
			return
		}
		out["user"] = u
	}
	c.JSON(200, out)
}

func (s *Server) submitNeedsLogin() bool { return len(s.Cfg.Providers) > 0 && !s.Cfg.AnonymousSubmit }

// GET /api/users/:provider/:login: public profile
func (s *Server) profile(c *gin.Context) {
	c.Header("Cache-Control", "no-store")
	id, err := s.St.UserByLogin(c, c.Param("provider"), c.Param("login"))
	if err != nil {
		fail(c, err)
		return
	}
	u, err := s.St.GetUser(c, id)
	if err != nil {
		fail(c, err)
		return
	}
	subs, err := s.St.Submissions(c, id)
	if err != nil {
		fail(c, err)
		return
	}
	me, err := s.user(c)
	if err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, gin.H{"user": u, "projects": subs, "me": me == id})
}

// DELETE /api/me/submissions/:id
func (s *Server) removeSubmission(c *gin.Context) {
	uid, ok := s.requireUser(c)
	if !ok {
		return
	}
	pid, ok := id(c)
	if !ok {
		return
	}
	if err := s.St.RemoveSubmission(c, uid, pid); err != nil {
		fail(c, err)
		return
	}
	c.JSON(200, gin.H{"ok": true})
}

// DELETE /api/me
func (s *Server) deleteMe(c *gin.Context) {
	uid, ok := s.requireUser(c)
	if !ok {
		return
	}
	if err := s.St.DeleteUser(c, uid); err != nil {
		fail(c, err)
		return
	}
	s.setCookie(c, sessionCookie, "", 0)
	c.JSON(200, gin.H{"ok": true})
}

// ---------------------------------------------------------------- protection

// forceHTTPS sends visitors of the public address who came over plain HTTP to HTTPS. The proxy
// in front says which one it was; requests without that header (health checks, LAN) pass.
func (s *Server) forceHTTPS(c *gin.Context) {
	if s.secure() && c.GetHeader("X-Forwarded-Proto") == "http" && strings.EqualFold("https://"+c.Request.Host, s.Cfg.PublicURL) {
		c.Redirect(308, s.Cfg.PublicURL+c.Request.URL.RequestURI())
		c.Abort()
	}
}

// sameOrigin refuses state-changing requests that another website makes a visitor's browser send.
func sameOrigin(c *gin.Context) {
	switch c.Request.Method {
	case "GET", "HEAD", "OPTIONS":
		return
	}
	if site := c.GetHeader("Sec-Fetch-Site"); site != "" {
		if site != "same-origin" && site != "none" {
			c.AbortWithStatusJSON(403, gin.H{"error": "cross-site request refused"})
		}
		return
	}
	if o := c.GetHeader("Origin"); o != "" { // browsers without Sec-Fetch-Site; scripts send neither
		if u, err := url.Parse(o); err != nil || !strings.EqualFold(u.Host, c.Request.Host) {
			c.AbortWithStatusJSON(403, gin.H{"error": "cross-site request refused"})
		}
	}
}

var inlineScript = regexp.MustCompile(`(?s)<script>(.*?)</script>`)

// securityHeaders allows exactly the inline scripts of the built index.html, and as the only
// foreign script Cloudflare Web Analytics, which Cloudflare inserts into pages it proxies.
func (s *Server) securityHeaders() gin.HandlerFunc {
	scripts := "'self' https://static.cloudflareinsights.com"
	if s.Web != nil {
		if b, err := fs.ReadFile(s.Web, "index.html"); err == nil {
			for _, m := range inlineScript.FindAllSubmatch(b, -1) {
				h := sha256.Sum256(m[1])
				scripts += " 'sha256-" + base64.StdEncoding.EncodeToString(h[:]) + "'"
			}
		}
	}
	csp := "default-src 'self'; script-src " + scripts + "; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; " +
		"connect-src 'self' https://cloudflareinsights.com; " +
		"object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
	return func(c *gin.Context) {
		c.Header("Content-Security-Policy", csp)
		c.Header("X-Content-Type-Options", "nosniff")
		c.Header("X-Frame-Options", "DENY")
		c.Header("Referrer-Policy", "strict-origin-when-cross-origin")
		if s.secure() {
			c.Header("Strict-Transport-Security", "max-age=15552000")
		}
	}
}
