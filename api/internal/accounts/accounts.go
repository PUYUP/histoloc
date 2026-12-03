// Package accounts finds the GitHub accounts of contributors.
//
// GitHub itself says which account a commit belongs to, so for every contributor a few of their
// commits are looked up. Only public commit hashes are sent, never names or emails, and nothing
// is guessed from a name: without an answer from GitHub there is no link.
package accounts

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"regexp"
	"strings"
	"time"

	"histoloc/api/internal/store"
)

const (
	batchPeople = 30          // x 3 commits per request
	sweepEvery  = time.Minute // costs one small query while nothing has changed
	retryAfter  = 10 * time.Minute
	fullSweep   = 24 * time.Hour // also without new commits: accounts are checked again after a while
)

type Resolver struct {
	St    *store.Store
	Token string
	URL   string // GraphQL endpoint

	swept map[int64]sweep
}

type sweep struct {
	stamp string
	at    time.Time
}

func New(st *store.Store, token string) *Resolver {
	return &Resolver{St: st, Token: token, URL: "https://api.github.com/graphql", swept: map[int64]sweep{}}
}

// Run looks up contributors without a known account until ctx ends.
func (r *Resolver) Run(ctx context.Context) {
	if r.Token == "" {
		log.Print("accounts: GITHUB_TOKEN is not set, contributors are not linked to GitHub")
		return
	}
	for {
		wait := sweepEvery
		if err := r.sweepAll(ctx); err != nil && ctx.Err() == nil {
			log.Printf("accounts: %v", err)
			wait = retryAfter // rate limit, GitHub or network trouble
			var he *httpError
			if errors.As(err, &he) && he.status == http.StatusUnauthorized {
				wait = time.Hour // the token is wrong or expired
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(wait):
		}
	}
}

func (r *Resolver) sweepAll(ctx context.Context) error {
	projects, err := r.St.GitHubProjects(ctx)
	if err != nil {
		return err
	}
	for _, p := range projects {
		id, stamp := p.ID, p.Stamp
		if s, ok := r.swept[id]; ok && s.stamp == stamp && time.Since(s.at) < fullSweep {
			continue
		}
		people, err := r.St.UnknownAccounts(ctx, id)
		if err != nil {
			return err
		}
		found := 0
		for len(people) > 0 {
			// one request covers one repository
			n := 1
			for n < len(people) && n < batchPeople && people[n].RepoURL == people[0].RepoURL {
				n++
			}
			logins, err := r.lookup(ctx, people[:n])
			if err != nil {
				return fmt.Errorf("project %d: %w", id, err)
			}
			if err := r.St.SaveAccounts(ctx, id, logins); err != nil {
				return err
			}
			for _, l := range logins {
				if l != nil {
					found++
				}
			}
			if people = people[n:]; len(people) == 0 {
				log.Printf("accounts: project %d: last lookup done, %d accounts found", id, found)
			}
		}
		r.swept[id] = sweep{stamp, time.Now()}
	}
	return nil
}

type httpError struct {
	status int
	body   string
}

func (e *httpError) Error() string { return fmt.Sprintf("GitHub answered %d: %s", e.status, e.body) }

var validLogin = regexp.MustCompile(`^[A-Za-z0-9_-]{1,64}$`)

// lookup returns an entry for every person: their login, or nil when GitHub knows none.
// All people must belong to the same repository.
func (r *Resolver) lookup(ctx context.Context, people []store.UnknownAccount) (map[string]*string, error) {
	out := make(map[string]*string, len(people))
	for _, p := range people {
		out[p.Key] = nil
	}
	path := strings.Split(strings.TrimSuffix(strings.TrimPrefix(people[0].RepoURL, "https://github.com/"), ".git"), "/")
	if len(path) != 2 {
		return out, nil
	}
	var q strings.Builder
	q.WriteString("query($owner:String!,$name:String!){repository(owner:$owner,name:$name){")
	for i, p := range people {
		for j, sha := range p.Commits {
			fmt.Fprintf(&q, "p%d_%d:object(oid:%q){...on Commit{author{user{login}}}}", i, j, fmt.Sprintf("%x", sha))
		}
	}
	q.WriteString("}}")
	body, err := json.Marshal(map[string]any{"query": q.String(), "variables": map[string]string{"owner": path[0], "name": path[1]}})
	if err != nil {
		return nil, err
	}

	var raw []byte
	for attempt := 1; ; attempt++ {
		raw, err = r.post(ctx, body)
		var he *httpError
		retry := err != nil && (!errors.As(err, &he) || he.status >= 500)
		if !retry || attempt == 3 {
			break
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(time.Duration(attempt) * 2 * time.Second):
		}
	}
	if err != nil {
		return nil, err
	}

	var resp struct {
		Data struct {
			Repository map[string]*struct {
				Author *struct {
					User *struct {
						Login string `json:"login"`
					} `json:"user"`
				} `json:"author"`
			} `json:"repository"`
		} `json:"data"`
		Errors []struct {
			Type    string `json:"type"`
			Message string `json:"message"`
		} `json:"errors"`
	}
	if err := json.Unmarshal(raw, &resp); err != nil {
		return nil, fmt.Errorf("bad answer from GitHub: %w", err)
	}
	if resp.Data.Repository == nil {
		if len(resp.Errors) > 0 && resp.Errors[0].Type == "NOT_FOUND" {
			return out, nil // repository deleted, renamed away or made private
		}
		msg := "no data"
		if len(resp.Errors) > 0 {
			msg = resp.Errors[0].Message
		}
		return nil, fmt.Errorf("GitHub: %s", msg)
	}
	for i, p := range people {
		var logins []string
		for j := range p.Commits {
			if o := resp.Data.Repository[fmt.Sprintf("p%d_%d", i, j)]; o != nil && o.Author != nil && o.Author.User != nil && validLogin.MatchString(o.Author.User.Login) {
				logins = append(logins, o.Author.User.Login)
			}
		}
		out[p.Key] = pick(logins)
	}
	return out, nil
}

// pick returns the most frequent login; on a tie the first one (newest commit).
func pick(logins []string) *string {
	count := map[string]int{}
	best := ""
	for _, l := range logins {
		count[l]++
	}
	for _, l := range logins {
		if best == "" || count[l] > count[best] {
			best = l
		}
	}
	if best == "" {
		return nil
	}
	return &best
}

func (r *Resolver) post(ctx context.Context, body []byte) ([]byte, error) {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, "POST", r.URL, bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+r.Token)
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("User-Agent", "histoloc")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil {
		return nil, err
	}
	if resp.StatusCode != 200 {
		return nil, &httpError{resp.StatusCode, string(raw[:min(len(raw), 200)])}
	}
	return raw, nil
}
