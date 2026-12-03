package store

import (
	"context"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"
)

// SavedResult is a cached statistics result as stored in the database.
type SavedResult struct {
	Key        string
	Project    int64
	Type       string
	Body       []byte
	Stamp      string
	Build      string
	ComputedAt time.Time
}

// LoadResult returns nil when there is none.
func (s *Store) LoadResult(ctx context.Context, key string) (*SavedResult, error) {
	r := SavedResult{Key: key}
	err := s.DB.QueryRow(ctx, `SELECT project_id, type, body, stamp, build, computed_at FROM cached_results WHERE key = $1`, key).
		Scan(&r.Project, &r.Type, &r.Body, &r.Stamp, &r.Build, &r.ComputedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	return &r, err
}

func (s *Store) SaveResult(ctx context.Context, r SavedResult) error {
	_, err := s.DB.Exec(ctx, `
INSERT INTO cached_results (key, project_id, type, body, stamp, build, computed_at) VALUES ($1, $2, $3, $4, $5, $6, $7)
ON CONFLICT (key) DO UPDATE SET type = EXCLUDED.type, body = EXCLUDED.body, stamp = EXCLUDED.stamp, build = EXCLUDED.build, computed_at = EXCLUDED.computed_at`,
		r.Key, r.Project, r.Type, r.Body, r.Stamp, r.Build, r.ComputedAt)
	return err
}

// PruneResults forgets what nobody has asked for lately (results in use are recomputed daily) and
// keeps at most max.
func (s *Store) PruneResults(ctx context.Context, older time.Duration, max int) error {
	_, err := s.DB.Exec(ctx, `DELETE FROM cached_results WHERE computed_at < $1
		OR key IN (SELECT key FROM cached_results ORDER BY computed_at DESC OFFSET $2)`, time.Now().Add(-older), max)
	return err
}
