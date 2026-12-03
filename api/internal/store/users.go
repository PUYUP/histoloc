package store

import (
	"context"
	"crypto/sha256"
	"errors"
	"sort"
	"time"

	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/auth"
)

const SessionTTL = 30 * 24 * time.Hour

var (
	ErrOtherUser     = errors.New("this account already belongs to another user")
	ErrSecondAccount = errors.New("another account of this provider is already connected")
)

type Identity struct {
	Provider string `json:"provider"`
	Login    string `json:"login"`
}

type User struct {
	ID         int64      `json:"-"`
	Name       string     `json:"name"`
	AvatarURL  string     `json:"avatar_url"`
	CreatedAt  time.Time  `json:"created_at"`
	Identities []Identity `json:"identities"` // first one = first connected
}

// SignIn finds or creates the user of a provider account. With linkTo, the account is connected
// to that user instead. Accounts are never merged by email or name.
func (s *Store) SignIn(ctx context.Context, provider string, p *auth.Profile, linkTo *int64) (userID int64, err error) {
	err = pgx.BeginFunc(ctx, s.DB, func(tx pgx.Tx) error {
		// two sign-ins of the same new account at once must not create two users
		if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtextextended($1, 0))`, "identity:"+provider+":"+p.ID); err != nil {
			return err
		}
		err := tx.QueryRow(ctx, `UPDATE identities SET login = $3, name = $4, avatar_url = $5, updated_at = now()
			WHERE provider = $1 AND provider_id = $2 RETURNING user_id`, provider, p.ID, p.Login, p.Name, p.AvatarURL).Scan(&userID)
		if err == nil {
			if linkTo != nil && *linkTo != userID {
				return ErrOtherUser
			}
			return nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		if linkTo != nil {
			userID = *linkTo
			var taken bool
			if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM identities WHERE user_id = $1 AND provider = $2)`, userID, provider).Scan(&taken); err != nil {
				return err
			}
			if taken {
				return ErrSecondAccount
			}
		} else if err := tx.QueryRow(ctx, `INSERT INTO users DEFAULT VALUES RETURNING id`).Scan(&userID); err != nil {
			return err
		}
		_, err = tx.Exec(ctx, `INSERT INTO identities (provider, provider_id, user_id, login, name, avatar_url) VALUES ($1, $2, $3, $4, $5, $6)`,
			provider, p.ID, userID, p.Login, p.Name, p.AvatarURL)
		return err
	})
	return
}

func hashToken(token string) []byte {
	h := sha256.Sum256([]byte(token))
	return h[:]
}

// CreateSession returns the secret for the cookie and clears out expired sessions.
func (s *Store) CreateSession(ctx context.Context, user int64) (string, error) {
	token := auth.Random()
	if _, err := s.DB.Exec(ctx, `DELETE FROM sessions WHERE expires_at < now()`); err != nil {
		return "", err
	}
	_, err := s.DB.Exec(ctx, `INSERT INTO sessions (token_hash, user_id, expires_at) VALUES ($1, $2, $3)`,
		hashToken(token), user, time.Now().Add(SessionTTL))
	return token, err
}

// SessionUser returns the user of a session, or pgx.ErrNoRows. renewed = the session was close to
// its end and has been extended, so the cookie should be set again.
func (s *Store) SessionUser(ctx context.Context, token string) (user int64, renewed bool, err error) {
	var expires time.Time
	err = s.DB.QueryRow(ctx, `SELECT user_id, expires_at FROM sessions WHERE token_hash = $1 AND expires_at > now()`, hashToken(token)).Scan(&user, &expires)
	if err == nil && time.Until(expires) < SessionTTL/2 {
		_, err = s.DB.Exec(ctx, `UPDATE sessions SET expires_at = $2 WHERE token_hash = $1`, hashToken(token), time.Now().Add(SessionTTL))
		renewed = err == nil
	}
	return
}

func (s *Store) DeleteSession(ctx context.Context, token string) error {
	_, err := s.DB.Exec(ctx, `DELETE FROM sessions WHERE token_hash = $1`, hashToken(token))
	return err
}

func (s *Store) GetUser(ctx context.Context, id int64) (*User, error) {
	u := User{ID: id, Identities: []Identity{}}
	if err := s.DB.QueryRow(ctx, `SELECT created_at FROM users WHERE id = $1`, id).Scan(&u.CreatedAt); err != nil {
		return nil, err
	}
	rows, err := s.DB.Query(ctx, `SELECT provider, login, name, avatar_url FROM identities WHERE user_id = $1 ORDER BY created_at, provider`, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var i Identity
		var name, avatar string
		if err := rows.Scan(&i.Provider, &i.Login, &name, &avatar); err != nil {
			return nil, err
		}
		u.Identities = append(u.Identities, i)
		if u.Name == "" {
			u.Name = name
		}
		if u.AvatarURL == "" {
			u.AvatarURL = avatar
		}
	}
	if u.Name == "" && len(u.Identities) > 0 {
		u.Name = u.Identities[0].Login
	}
	return &u, rows.Err()
}

// UserByLogin finds who used a login last.
func (s *Store) UserByLogin(ctx context.Context, provider, login string) (id int64, err error) {
	err = s.DB.QueryRow(ctx, `SELECT user_id FROM identities WHERE provider = $1 AND lower(login) = lower($2) ORDER BY updated_at DESC LIMIT 1`,
		provider, login).Scan(&id)
	return
}

// DeleteUser removes the person, their sessions and their list. Projects stay: they are public
// statistics that others may use.
func (s *Store) DeleteUser(ctx context.Context, id int64) error {
	_, err := s.DB.Exec(ctx, `DELETE FROM users WHERE id = $1`, id)
	return err
}

func (s *Store) AddSubmission(ctx context.Context, user, project int64) error {
	_, err := s.DB.Exec(ctx, `INSERT INTO submissions (user_id, project_id) VALUES ($1, $2) ON CONFLICT DO NOTHING`, user, project)
	return err
}

func (s *Store) RemoveSubmission(ctx context.Context, user, project int64) error {
	_, err := s.DB.Exec(ctx, `DELETE FROM submissions WHERE user_id = $1 AND project_id = $2`, user, project)
	return err
}

type Submission struct {
	ProjectSummary
	SubmittedAt time.Time `json:"submitted_at"`
}

// Submissions lists the projects a user submitted, newest first.
func (s *Store) Submissions(ctx context.Context, user int64) ([]Submission, error) {
	rows, err := s.DB.Query(ctx, `SELECT project_id, created_at FROM submissions WHERE user_id = $1`, user)
	if err != nil {
		return nil, err
	}
	at := map[int64]time.Time{}
	var id int64
	var t time.Time
	if _, err := pgx.ForEachRow(rows, []any{&id, &t}, func() error { at[id] = t; return nil }); err != nil {
		return nil, err
	}
	out := []Submission{}
	if len(at) == 0 {
		return out, nil
	}
	ps, err := s.projects(ctx, `p.id IN (SELECT project_id FROM submissions WHERE user_id = $1)`, user)
	if err != nil {
		return nil, err
	}
	for _, p := range ps {
		out = append(out, Submission{p, at[p.ID]})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].SubmittedAt.After(out[j].SubmittedAt) })
	return out, nil
}
