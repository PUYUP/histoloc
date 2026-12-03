package accounts

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"histoloc/api/internal/store"
)

func TestLookup(t *testing.T) {
	answer, status, calls := "", 200, 0
	var got string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls++
		b, _ := io.ReadAll(r.Body)
		got = string(b)
		if r.Header.Get("Authorization") != "Bearer t" {
			t.Error("token not sent")
		}
		w.WriteHeader(status)
		_, _ = io.WriteString(w, answer)
	}))
	defer srv.Close()
	r := New(nil, "t")
	r.URL = srv.URL
	people := []store.UnknownAccount{
		{Key: "n:ann", RepoURL: "https://github.com/o/r.git", Commits: [][]byte{{0xab, 1}, {0xab, 2}, {0xab, 3}}},
		{Key: "n:bob", RepoURL: "https://github.com/o/r.git", Commits: [][]byte{{0xcd, 1}}},
		{Key: "n:eve", RepoURL: "https://github.com/o/r.git", Commits: [][]byte{{0xef, 1}}},
	}

	// most frequent login wins; unlinked, missing and malformed answers give no link
	answer = `{"data":{"repository":{
	  "p0_0":{"author":{"user":{"login":"other"}}},"p0_1":{"author":{"user":{"login":"ann"}}},"p0_2":{"author":{"user":{"login":"ann"}}},
	  "p1_0":{"author":{"user":null}},"p2_0":{"author":{"user":{"login":"x/../y"}}}}}}`
	m, err := r.lookup(context.Background(), people)
	if err != nil || len(m) != 3 || m["n:ann"] == nil || *m["n:ann"] != "ann" || m["n:bob"] != nil || m["n:eve"] != nil {
		t.Fatalf("got %v, %v", m, err)
	}
	if !strings.Contains(got, "ab01") || !strings.Contains(got, `"owner":"o"`) || strings.Contains(got, "n:ann") {
		t.Fatalf("unexpected request %s", got)
	}

	// a vanished repository is an answer (nobody found), a rate limit is an error
	answer = `{"data":{"repository":null},"errors":[{"type":"NOT_FOUND","message":"x"}]}`
	if m, err := r.lookup(context.Background(), people); err != nil || len(m) != 3 || m["n:ann"] != nil {
		t.Fatalf("got %v, %v", m, err)
	}
	answer = `{"errors":[{"type":"RATE_LIMITED","message":"API rate limit exceeded"}]}`
	if _, err := r.lookup(context.Background(), people); err == nil {
		t.Fatal("rate limit ignored")
	}

	// a refused token is not retried
	status, calls = 401, 0
	if _, err := r.lookup(context.Background(), people); err == nil || calls != 1 {
		t.Fatalf("err %v after %d calls", err, calls)
	}
}
