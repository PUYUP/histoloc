// Package auth signs people in with GitHub and GitLab (OAuth 2 authorization code flow + PKCE).
//
// Only the public profile is requested and read once; the access token is thrown away. Works
// with a GitHub OAuth App and equally with a GitHub App.
package auth

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"
)

type Provider struct {
	Name         string // github | gitlab
	ClientID     string
	ClientSecret string
	Scope        string
	AuthorizeURL string
	TokenURL     string
	UserURL      string
}

// Profile is the public identity of a person at a provider.
type Profile struct {
	ID        string
	Login     string
	Name      string
	AvatarURL string
}

func GitHub(id, secret string) *Provider {
	return &Provider{
		Name: "github", ClientID: id, ClientSecret: secret, // no scope = public data only
		AuthorizeURL: "https://github.com/login/oauth/authorize",
		TokenURL:     "https://github.com/login/oauth/access_token",
		UserURL:      "https://api.github.com/user",
	}
}

func GitLab(id, secret string) *Provider {
	return &Provider{
		Name: "gitlab", ClientID: id, ClientSecret: secret, Scope: "read_user",
		AuthorizeURL: "https://gitlab.com/oauth/authorize",
		TokenURL:     "https://gitlab.com/oauth/token",
		UserURL:      "https://gitlab.com/api/v4/user",
	}
}

// Random returns 256 random bits as URL-safe text.
func Random() string {
	b := make([]byte, 32)
	_, _ = rand.Read(b) // never fails (crypto/rand)
	return base64.RawURLEncoding.EncodeToString(b)
}

// LoginURL is where the browser is sent to sign in.
func (p *Provider) LoginURL(redirectURI, state, verifier string) string {
	sum := sha256.Sum256([]byte(verifier))
	q := url.Values{
		"client_id": {p.ClientID}, "redirect_uri": {redirectURI}, "response_type": {"code"}, "state": {state},
		"code_challenge": {base64.RawURLEncoding.EncodeToString(sum[:])}, "code_challenge_method": {"S256"},
	}
	if p.Scope != "" {
		q.Set("scope", p.Scope)
	}
	return p.AuthorizeURL + "?" + q.Encode()
}

// Exchange turns the code of a callback into the person's profile.
func (p *Provider) Exchange(ctx context.Context, code, redirectURI, verifier string) (*Profile, error) {
	ctx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	form := url.Values{
		"client_id": {p.ClientID}, "client_secret": {p.ClientSecret}, "code": {code},
		"grant_type": {"authorization_code"}, "redirect_uri": {redirectURI}, "code_verifier": {verifier},
	}
	req, err := http.NewRequestWithContext(ctx, "POST", p.TokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	var tok struct {
		AccessToken string `json:"access_token"`
		Error       string `json:"error"`
	}
	if err := call(req, &tok); err != nil {
		return nil, fmt.Errorf("token: %w", err)
	}
	if tok.AccessToken == "" { // GitHub reports errors with status 200
		return nil, fmt.Errorf("token: refused (%q)", tok.Error)
	}

	req, err = http.NewRequestWithContext(ctx, "GET", p.UserURL, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+tok.AccessToken)
	var u struct {
		ID        json.Number `json:"id"`
		Login     string      `json:"login"`    // GitHub
		Username  string      `json:"username"` // GitLab
		Name      string      `json:"name"`
		AvatarURL string      `json:"avatar_url"`
	}
	if err := call(req, &u); err != nil {
		return nil, fmt.Errorf("profile: %w", err)
	}
	prof := &Profile{ID: u.ID.String(), Login: u.Login, Name: u.Name, AvatarURL: u.AvatarURL}
	if prof.Login == "" {
		prof.Login = u.Username
	}
	if prof.ID == "" || prof.Login == "" {
		return nil, errors.New("profile: incomplete answer")
	}
	if a, err := url.Parse(prof.AvatarURL); err != nil || a.Scheme != "https" {
		prof.AvatarURL = ""
	}
	return prof, nil
}

func call(req *http.Request, out any) error {
	req.Header.Set("Accept", "application/json")
	req.Header.Set("User-Agent", "histoloc")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("status %d", resp.StatusCode) // the body may repeat secrets
	}
	return json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(out)
}
