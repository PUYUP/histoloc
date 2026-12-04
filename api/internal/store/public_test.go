package store

import "testing"

func TestPublic(t *testing.T) {
	for in, want := range map[string]string{
		"ricow@chromium.org":                    "ricow",
		"Ann Lee":                               "Ann Lee",
		"Ann <ann.lee+x@mail.example.com>, Ben": "Ann <ann.lee+x>, Ben",
		"Bump actions/checkout@v4":              "Bump actions/checkout@v4",
	} {
		if got := public(in); got != want {
			t.Errorf("%q: %q, not %q", in, got, want)
		}
	}
}
