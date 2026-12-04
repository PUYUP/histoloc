// Package repourl validates user-submitted repository URLs and reduces them to
// one canonical form, so the same repo submitted twice maps to one record.
package repourl

import (
	"errors"
	"fmt"
	"net/url"
	"regexp"
	"strings"
)

type Repo struct {
	Host string   // github.com
	Path []string // [laravel framework]
}

// URL is the canonical clone URL, e.g. https://github.com/laravel/framework.git
func (r Repo) URL() string { return "https://" + r.Host + "/" + strings.Join(r.Path, "/") + ".git" }

// Slug is the public identifier, e.g. github.com/laravel/framework
func (r Repo) Slug() string { return r.Host + "/" + strings.Join(r.Path, "/") }

func (r Repo) Name() string { return r.Path[len(r.Path)-1] }

var (
	ErrHost   = errors.New("host not allowed: use github.com, gitlab.com, codeberg.org, bitbucket.org or *.googlesource.com")
	ErrFormat = errors.New("not a repository URL (expected https://host/owner/repo)")
	segment   = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$`)
)

// hosts and how many path segments a repo has (0 = 2 or more, e.g. GitLab subgroups)
var hosts = map[string]int{
	"github.com":    2,
	"codeberg.org":  2,
	"bitbucket.org": 2,
	"gitlab.com":    0,
}

func Parse(raw string) (Repo, error) {
	s := strings.TrimSpace(raw)
	if s == "" || len(s) > 300 {
		return Repo{}, ErrFormat
	}
	// scp-like git@github.com:owner/repo.git
	if strings.HasPrefix(s, "git@") {
		if host, path, ok := strings.Cut(strings.TrimPrefix(s, "git@"), ":"); ok {
			s = "https://" + host + "/" + path
		}
	}
	if !strings.Contains(s, "://") {
		s = "https://" + s
	}
	u, err := url.Parse(s)
	if err != nil || (u.Scheme != "https" && u.Scheme != "http") || u.User != nil || u.Port() != "" {
		return Repo{}, ErrFormat
	}
	host := strings.ToLower(strings.TrimPrefix(u.Hostname(), "www."))
	want, ok := hosts[host]
	googlesource := strings.HasSuffix(host, ".googlesource.com") && segment.MatchString(strings.TrimSuffix(host, ".googlesource.com"))
	if !ok && !googlesource {
		return Repo{}, ErrHost
	}

	p := strings.Trim(u.Path, "/")
	p = strings.TrimSuffix(p, ".git")
	// drop UI suffixes: github.com/o/r/tree/main, gitlab.com/g/r/-/tree/main
	if i := strings.Index(p, "/-/"); i >= 0 {
		p = p[:i]
	}
	parts := strings.Split(p, "/")
	if want == 2 && len(parts) > 2 {
		parts = parts[:2]
	}
	if len(parts) < 2 && !googlesource || len(parts) < 1 || len(parts) > 6 {
		return Repo{}, ErrFormat
	}
	for i, seg := range parts {
		if !segment.MatchString(seg) || strings.Contains(seg, "..") {
			return Repo{}, ErrFormat
		}
		if !googlesource { // these hosts are case-insensitive
			parts[i] = strings.ToLower(seg)
		}
	}
	return Repo{Host: host, Path: parts}, nil
}

// FileURL is the web page of a file at a commit; repo is a canonical clone URL. "" = unknown host.
func FileURL(repo, sha, path string) string {
	base := strings.TrimSuffix(repo, ".git")
	u, err := url.Parse(base)
	if err != nil || u.Scheme != "https" {
		return ""
	}
	segs := strings.Split(path, "/")
	for i := range segs {
		segs[i] = url.PathEscape(segs[i])
	}
	mid := ""
	switch {
	case u.Host == "github.com":
		mid = "/blob/"
	case u.Host == "gitlab.com":
		mid = "/-/blob/"
	case u.Host == "codeberg.org":
		mid = "/src/commit/"
	case u.Host == "bitbucket.org":
		mid = "/src/"
	case strings.HasSuffix(u.Host, ".googlesource.com"):
		mid = "/+/"
	default:
		return ""
	}
	return base + mid + sha + "/" + strings.Join(segs, "/")
}

// CommitURL is the web page of a commit; repo is a canonical clone URL. "" = unknown host.
func CommitURL(repo, sha string) string {
	base := strings.TrimSuffix(repo, ".git")
	u, err := url.Parse(base)
	if err != nil || u.Scheme != "https" {
		return ""
	}
	switch {
	case u.Host == "github.com", u.Host == "codeberg.org":
		return base + "/commit/" + sha
	case u.Host == "gitlab.com":
		return base + "/-/commit/" + sha
	case u.Host == "bitbucket.org":
		return base + "/commits/" + sha
	case strings.HasSuffix(u.Host, ".googlesource.com"):
		return base + "/+/" + sha
	}
	return ""
}

// LinesURL is FileURL with lines from..to marked.
func LinesURL(repo, sha, path string, from, to int) string {
	u := FileURL(repo, sha, path)
	switch {
	case u == "":
		return ""
	case strings.HasPrefix(u, "https://gitlab.com/"):
		return fmt.Sprintf("%s#L%d-%d", u, from, to)
	case strings.HasPrefix(u, "https://bitbucket.org/"):
		return fmt.Sprintf("%s#lines-%d:%d", u, from, to)
	case strings.Contains(u, ".googlesource.com/"):
		return fmt.Sprintf("%s#%d", u, from)
	}
	return fmt.Sprintf("%s#L%d-L%d", u, from, to)
}
