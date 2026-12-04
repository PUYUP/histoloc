package repourl

import "testing"

func TestParse(t *testing.T) {
	ok := map[string]string{
		"https://github.com/laravel/framework":           "https://github.com/laravel/framework.git",
		"github.com/Laravel/Framework.git":               "https://github.com/laravel/framework.git",
		"https://github.com/laravel/framework/tree/13.x": "https://github.com/laravel/framework.git",
		"git@github.com:laravel/framework.git":           "https://github.com/laravel/framework.git",
		"https://gitlab.com/group/sub/proj/-/tree/main":  "https://gitlab.com/group/sub/proj.git",
		"https://chromium.googlesource.com/chromium/src": "https://chromium.googlesource.com/chromium/src.git",
	}
	for in, want := range ok {
		r, err := Parse(in)
		if err != nil {
			t.Errorf("%s: %v", in, err)
			continue
		}
		if r.URL() != want {
			t.Errorf("%s: got %s want %s", in, r.URL(), want)
		}
	}
	bad := []string{
		"", "file:///etc/passwd", "https://127.0.0.1/a/b", "https://evil.com/a/b",
		"https://github.com/laravel", "https://user:pw@github.com/a/b", "https://github.com:8443/a/b",
		"https://github.com/../b", "ssh://github.com/a/b", "https://notgooglesource.com/a",
	}
	for _, in := range bad {
		if r, err := Parse(in); err == nil {
			t.Errorf("%s: expected error, got %s", in, r.URL())
		}
	}
}

func TestFileURL(t *testing.T) {
	for _, c := range [][3]string{
		{"https://github.com/o/r.git", "a/b c#1.php", "https://github.com/o/r/blob/abc/a/b%20c%231.php"},
		{"https://gitlab.com/g/s/r.git", "x.go", "https://gitlab.com/g/s/r/-/blob/abc/x.go"},
		{"https://codeberg.org/o/r.git", "x.go", "https://codeberg.org/o/r/src/commit/abc/x.go"},
		{"https://chromium.googlesource.com/chromium/src.git", "DEPS", "https://chromium.googlesource.com/chromium/src/+/abc/DEPS"},
		{"https://example.com/o/r.git", "x", ""},
	} {
		if got := FileURL(c[0], "abc", c[1]); got != c[2] {
			t.Errorf("%s %s: got %s", c[0], c[1], got)
		}
	}
}

func TestCommitURL(t *testing.T) {
	for repo, want := range map[string]string{
		"https://github.com/o/r.git":                         "https://github.com/o/r/commit/abc",
		"https://gitlab.com/g/s/r.git":                       "https://gitlab.com/g/s/r/-/commit/abc",
		"https://codeberg.org/o/r.git":                       "https://codeberg.org/o/r/commit/abc",
		"https://bitbucket.org/o/r.git":                      "https://bitbucket.org/o/r/commits/abc",
		"https://chromium.googlesource.com/chromium/src.git": "https://chromium.googlesource.com/chromium/src/+/abc",
		"https://example.com/o/r.git":                        "",
	} {
		if got := CommitURL(repo, "abc"); got != want {
			t.Errorf("%s: got %s", repo, got)
		}
	}
}

func TestLinesURL(t *testing.T) {
	for repo, want := range map[string]string{
		"https://github.com/o/r.git":    "https://github.com/o/r/blob/abc/a.go#L3-L9",
		"https://gitlab.com/g/r.git":    "https://gitlab.com/g/r/-/blob/abc/a.go#L3-9",
		"https://bitbucket.org/o/r.git": "https://bitbucket.org/o/r/src/abc/a.go#lines-3:9",
		"https://example.com/o/r.git":   "",
	} {
		if got := LinesURL(repo, "abc", "a.go", 3, 9); got != want {
			t.Errorf("%s: got %s", repo, got)
		}
	}
}
