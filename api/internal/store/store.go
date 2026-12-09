// Package store holds every SQL statement the API runs.
package store

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

type Store struct{ DB *pgxpool.Pool }

func Open(ctx context.Context, url string) (*Store, error) {
	db, err := pgxpool.New(ctx, url)
	if err != nil {
		return nil, err
	}
	for i := 0; ; i++ { // postgres may still be starting under docker compose
		if err = db.Ping(ctx); err == nil || i == 30 {
			break
		}
		time.Sleep(time.Second)
	}
	return &Store{DB: db}, err
}

// Migrate applies db/migrations/*.sql in name order, each once, under an advisory lock.
func (s *Store) Migrate(ctx context.Context, dir string) error {
	files, err := filepath.Glob(filepath.Join(dir, "*.sql"))
	if err != nil {
		return err
	}
	if len(files) == 0 {
		return fmt.Errorf("no migrations found in %s", dir)
	}
	sort.Strings(files)
	conn, err := s.DB.Acquire(ctx)
	if err != nil {
		return err
	}
	defer conn.Release()
	if _, err := conn.Exec(ctx, `SELECT pg_advisory_lock(727001)`); err != nil {
		return err
	}
	defer conn.Exec(context.Background(), `SELECT pg_advisory_unlock(727001)`)
	if _, err := conn.Exec(ctx, `CREATE TABLE IF NOT EXISTS schema_migrations (version text PRIMARY KEY, applied_at timestamptz NOT NULL DEFAULT now())`); err != nil {
		return err
	}
	for _, f := range files {
		v := filepath.Base(f)
		var done bool
		if err := conn.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = $1)`, v).Scan(&done); err != nil {
			return err
		}
		if done {
			continue
		}
		sql, err := os.ReadFile(f)
		if err != nil {
			return err
		}
		err = pgx.BeginFunc(ctx, conn, func(tx pgx.Tx) error {
			if _, err := tx.Exec(ctx, string(sql)); err != nil {
				return err
			}
			_, err := tx.Exec(ctx, `INSERT INTO schema_migrations (version) VALUES ($1)`, v)
			return err
		})
		if err != nil {
			return fmt.Errorf("migration %s: %w", v, err)
		}
	}
	return nil
}

// ---------------------------------------------------------------- projects

type Totals struct {
	Files   int64 `json:"files"`
	Code    int64 `json:"code"`
	Comment int64 `json:"comment"`
	Blank   int64 `json:"blank"`
	Text    int64 `json:"text"` // lines of files that are no program (line rules 2)
}

type ProjectSummary struct {
	ID          int64      `json:"id"`
	Slug        string     `json:"slug"`
	Name        string     `json:"name"`
	Description string     `json:"description"`
	Curated     bool       `json:"curated"`
	Snapshots   int64      `json:"snapshots"`
	Done        int64      `json:"done"`
	LatestAt    *time.Time `json:"latest_at"`
	Latest      Totals     `json:"latest"`
}

// latestCTE: what a project consists of today: HEAD of every repository it is made of (framework
// and skeleton), or its newest snapshot when no source tracks HEAD.
const latestCTE = `
WITH done AS (
    SELECT s.project_id, sn.id, sn.committed_at, sn.kind = 'head' AS head,
           row_number() OVER (PARTITION BY s.project_id ORDER BY (sn.kind = 'head') DESC, sn.committed_at DESC NULLS LAST) rn
      FROM snapshots sn JOIN sources s ON s.id = sn.source_id
     WHERE sn.status = 'done'),
latest AS (SELECT project_id, id, committed_at FROM done WHERE head OR rn = 1)`

// ListProjects returns what the front page shows.
func (s *Store) ListProjects(ctx context.Context) ([]ProjectSummary, error) {
	return s.projects(ctx, "p.listed")
}

// projects summarises the projects matching a fixed SQL condition.
func (s *Store) projects(ctx context.Context, where string, args ...any) ([]ProjectSummary, error) {
	rows, err := s.DB.Query(ctx, latestCTE+`
SELECT p.id, p.slug, p.name, p.description, p.curated,
       (SELECT count(*) FROM snapshots sn JOIN sources so ON so.id = sn.source_id WHERE so.project_id = p.id),
       (SELECT count(*) FROM snapshots sn JOIN sources so ON so.id = sn.source_id WHERE so.project_id = p.id AND sn.status = 'done'),
       (SELECT max(l.committed_at) FROM latest l WHERE l.project_id = p.id),
       COALESCE(sum(st.files), 0), COALESCE(sum(st.code), 0), COALESCE(sum(st.comment), 0), COALESCE(sum(st.blank), 0),
       COALESCE(sum(st.text), 0)
  FROM projects p
  LEFT JOIN latest l ON l.project_id = p.id
  LEFT JOIN snapshot_stats st ON st.snapshot_id = l.id
 WHERE `+where+`
 GROUP BY p.id
 ORDER BY p.curated DESC, p.name`, args...)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (ProjectSummary, error) {
		var p ProjectSummary
		err := r.Scan(&p.ID, &p.Slug, &p.Name, &p.Description, &p.Curated, &p.Snapshots, &p.Done,
			&p.LatestAt, &p.Latest.Files, &p.Latest.Code, &p.Latest.Comment, &p.Latest.Blank, &p.Latest.Text)
		return p, err
	})
}

type Source struct {
	ID            int64      `json:"id"`
	Series        string     `json:"series"`
	URL           string     `json:"url"`
	ComponentRoot string     `json:"component_root"`
	LastCheckedAt *time.Time `json:"last_checked_at"`
	LastError     *string    `json:"last_error"`
	ChurnSince    *string    `json:"churn_since"` // YYYY-MM-DD, null = all history
	Status        StatusMap  `json:"status"`
}

type StatusMap map[string]int64

type Project struct {
	ID          int64    `json:"id"`
	Slug        string   `json:"slug"`
	Name        string   `json:"name"`
	Description string   `json:"description"`
	Curated     bool     `json:"curated"`
	Listed      bool     `json:"listed"`
	Myers       bool     `json:"myers"` // git's own line counts are available for every source
	Sources     []Source `json:"sources"`
}

// slugIs matches a project's name in an address ($1). Names of repositories are stored in lower
// case, and people write them as on GitHub: WordPress/WordPress.
const slugIs = `slug = COALESCE((SELECT slug FROM projects WHERE slug = $1), lower($1))`

func (s *Store) ProjectBySlug(ctx context.Context, slug string) (int64, error) {
	var id int64
	err := s.DB.QueryRow(ctx, `SELECT id FROM projects WHERE `+slugIs, slug).Scan(&id)
	return id, err
}

func (s *Store) GetProject(ctx context.Context, id int64) (*Project, error) {
	var p Project
	err := s.DB.QueryRow(ctx, `UPDATE projects SET last_viewed_at = now() WHERE id = $1
		RETURNING id, slug, name, description, curated, listed`, id).
		Scan(&p.ID, &p.Slug, &p.Name, &p.Description, &p.Curated, &p.Listed)
	if err != nil {
		return nil, err
	}
	if err := s.DB.QueryRow(ctx, `SELECT COALESCE(bool_and(myers), false) FROM sources WHERE project_id = $1`, id).Scan(&p.Myers); err != nil {
		return nil, err
	}
	rows, err := s.DB.Query(ctx, `
SELECT s.id, s.series, r.url, s.component_root, s.last_checked_at, s.last_error,
       CASE WHEN s.churn THEN s.churn_since::text END,
       COALESCE((SELECT jsonb_object_agg(status, n) FROM
                 (SELECT status, count(*) n FROM snapshots WHERE source_id = s.id GROUP BY status) x), '{}')
  FROM sources s JOIN repos r ON r.id = s.repo_id
 WHERE s.project_id = $1 ORDER BY s.id`, id)
	if err != nil {
		return nil, err
	}
	p.Sources, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (Source, error) {
		var src Source
		var st []byte
		err := r.Scan(&src.ID, &src.Series, &src.URL, &src.ComponentRoot, &src.LastCheckedAt, &src.LastError, &src.ChurnSince, &st)
		if err == nil {
			err = json.Unmarshal(st, &src.Status)
		}
		return src, err
	})
	return &p, err
}

// Point is one snapshot on the timeline with totals per kind (src, tests, vendor, ...).
type Point struct {
	ID         int64             `json:"id"`
	Series     string            `json:"series"`
	Kind       string            `json:"kind"`
	Ref        string            `json:"ref"`
	At         *time.Time        `json:"at"`
	Major      *int32            `json:"major"`
	Prerelease bool              `json:"prerelease"`
	ByKind     map[string]Totals `json:"by_kind"`
	// churn vs the previous snapshot: previous day, previous version of the same major or, for the
	// first release of a major, the first one of the major before
	Added   *int64  `json:"added"`
	Removed *int64  `json:"removed"`
	BaseRef *string `json:"base_ref"`
}

func (s *Store) Series(ctx context.Context, project int64, kinds []string) ([]Point, error) {
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}
	// thousands of cheap index lookups: compiling the query took longer than running it
	tx, err := s.DB.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `SET LOCAL jit = off`); err != nil {
		return nil, err
	}
	rows, err := tx.Query(ctx, `
SELECT sn.id, so.series, sn.kind, sn.ref_name, sn.committed_at, sn.v_major, sn.prerelease,
       k.by_kind, ch.added, ch.removed, ch.base_ref
  FROM snapshots sn
  JOIN sources so ON so.id = sn.source_id
  LEFT JOIN LATERAL (
        SELECT COALESCE(jsonb_object_agg(kind, jsonb_build_array(files, code, comment, blank, text)), '{}') by_kind
          FROM (SELECT kind, sum(files) files, sum(code) code, sum(comment) comment, sum(blank) blank, sum(text) text
                  FROM snapshot_stats WHERE snapshot_id = sn.id GROUP BY kind) x) k ON true
  LEFT JOIN LATERAL (
        SELECT COALESCE(sum(cs.lines_added), 0)::bigint added, COALESCE(sum(cs.lines_removed), 0)::bigint removed,
               max(b.ref_name) base_ref
          FROM churn_pairs cp
          LEFT JOIN churn_stats cs ON cs.pair_id = cp.id
          LEFT JOIN snapshots b ON b.id = cp.base_snapshot_id
         WHERE cp.snapshot_id = sn.id AND cp.kind IN ('prev', 'major') AND cp.status = 'done' AND cp.new_sha = sn.commit_sha
         GROUP BY cp.id ORDER BY cp.kind = 'prev' DESC LIMIT 1) ch ON true
 WHERE sn.source_id IN (`+src+`) AND sn.status = 'done' AND sn.kind = ANY($1)
 ORDER BY sn.committed_at NULLS LAST, sn.id`, kinds)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (Point, error) {
		var p Point
		var raw []byte
		if err := r.Scan(&p.ID, &p.Series, &p.Kind, &p.Ref, &p.At, &p.Major, &p.Prerelease, &raw,
			&p.Added, &p.Removed, &p.BaseRef); err != nil {
			return p, err
		}
		var m map[string][5]int64
		if err := json.Unmarshal(raw, &m); err != nil {
			return p, err
		}
		p.ByKind = make(map[string]Totals, len(m))
		for k, v := range m {
			p.ByKind[k] = Totals{Files: v[0], Code: v[1], Comment: v[2], Blank: v[3], Text: v[4]}
		}
		return p, nil
	})
}

type StatRow struct {
	Component string `json:"component"`
	Kind      string `json:"kind"`
	Language  string `json:"language"`
	Totals
}

type ChurnRow struct {
	Component     string `json:"component"`
	Kind          string `json:"kind"`
	Language      string `json:"language"`
	FilesAdded    int64  `json:"files_added"`
	FilesRemoved  int64  `json:"files_removed"`
	FilesModified int64  `json:"files_modified"`
	FilesMoved    int64  `json:"files_moved"`
	LinesAdded    int64  `json:"lines_added"`
	LinesRemoved  int64  `json:"lines_removed"`
	NetCode       int64  `json:"net_code"`
	NetComment    int64  `json:"net_comment"`
	NetBlank      int64  `json:"net_blank"`
	NetText       int64  `json:"net_text"`
}

// ChurnSection compares a snapshot with one base: "prev" (previous day/version) or "major".
type ChurnSection struct {
	Kind    string     `json:"kind"`
	BaseID  *int64     `json:"base_id"`
	BaseRef *string    `json:"base_ref"`
	Rows    []ChurnRow `json:"rows"`
}

// SnapshotProject: whose snapshot it is, so the page can say what it is a snapshot of.
type SnapshotProject struct {
	Slug        string `json:"slug"`
	Name        string `json:"name"`
	Description string `json:"description"`
	Repo        string `json:"repo"` // web address of the repository, without ".git"
}

type Snapshot struct {
	Point
	Project SnapshotProject `json:"project"`
	Commit  string          `json:"commit"`
	Metrics json.RawMessage `json:"metrics"`
	Stats   []StatRow       `json:"stats"`
	Churn   []ChurnSection  `json:"churn"`
}

func (s *Store) GetSnapshot(ctx context.Context, id int64) (*Snapshot, error) {
	var sn Snapshot
	var sha []byte
	err := s.DB.QueryRow(ctx, `
SELECT sn.id, so.series, sn.kind, sn.ref_name, sn.committed_at, sn.v_major, sn.prerelease, sn.commit_sha,
       COALESCE(sn.metrics, '{}'), p.slug, p.name, p.description, COALESCE(r.url, '')
  FROM snapshots sn JOIN sources so ON so.id = sn.source_id JOIN projects p ON p.id = so.project_id
  LEFT JOIN repos r ON r.id = so.repo_id WHERE sn.id = $1`, id).
		Scan(&sn.ID, &sn.Series, &sn.Kind, &sn.Ref, &sn.At, &sn.Major, &sn.Prerelease, &sha, &sn.Metrics,
			&sn.Project.Slug, &sn.Project.Name, &sn.Project.Description, &sn.Project.Repo)
	if err != nil {
		return nil, err
	}
	sn.Commit = fmt.Sprintf("%x", sha)
	sn.Project.Repo = strings.TrimSuffix(sn.Project.Repo, ".git")
	rows, err := s.DB.Query(ctx, `SELECT component, kind, language, files, code, comment, blank, text
		FROM snapshot_stats WHERE snapshot_id = $1 ORDER BY code DESC`, id)
	if err != nil {
		return nil, err
	}
	sn.Stats, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (StatRow, error) {
		var x StatRow
		err := r.Scan(&x.Component, &x.Kind, &x.Language, &x.Files, &x.Code, &x.Comment, &x.Blank, &x.Text)
		return x, err
	})
	if err != nil {
		return nil, err
	}
	crows, err := s.DB.Query(ctx, `
SELECT cp.kind, b.id, b.ref_name, cs.component, cs.kind, cs.language,
       cs.files_added, cs.files_removed, cs.files_modified, cs.files_moved,
       cs.lines_added, cs.lines_removed, cs.net_code, cs.net_comment, cs.net_blank, cs.net_text
  FROM churn_pairs cp
  JOIN snapshots sn ON sn.id = cp.snapshot_id AND sn.commit_sha = cp.new_sha
  LEFT JOIN snapshots b ON b.id = cp.base_snapshot_id
  LEFT JOIN churn_stats cs ON cs.pair_id = cp.id
 WHERE cp.snapshot_id = $1 AND cp.status = 'done'
 ORDER BY cp.kind DESC, cs.lines_added + cs.lines_removed DESC NULLS LAST`, id)
	if err != nil {
		return nil, err
	}
	defer crows.Close()
	sn.Churn = []ChurnSection{}
	idx := map[string]int{}
	for crows.Next() {
		var kind string
		var baseID *int64
		var baseRef, comp, k, lang *string
		var v [10]*int64
		if err := crows.Scan(&kind, &baseID, &baseRef, &comp, &k, &lang,
			&v[0], &v[1], &v[2], &v[3], &v[4], &v[5], &v[6], &v[7], &v[8], &v[9]); err != nil {
			return nil, err
		}
		i, ok := idx[kind]
		if !ok {
			i = len(sn.Churn)
			idx[kind] = i
			sn.Churn = append(sn.Churn, ChurnSection{Kind: kind, BaseID: baseID, BaseRef: baseRef, Rows: []ChurnRow{}})
		}
		if comp == nil { // pair done, nothing changed
			continue
		}
		n := func(p *int64) int64 {
			if p == nil {
				return 0
			}
			return *p
		}
		sn.Churn[i].Rows = append(sn.Churn[i].Rows, ChurnRow{
			Component: *comp, Kind: *k, Language: *lang,
			FilesAdded: n(v[0]), FilesRemoved: n(v[1]), FilesModified: n(v[2]), FilesMoved: n(v[3]),
			LinesAdded: n(v[4]), LinesRemoved: n(v[5]), NetCode: n(v[6]), NetComment: n(v[7]), NetBlank: n(v[8]), NetText: n(v[9]),
		})
	}
	return &sn, crows.Err()
}

// truncTo is date_trunc, except that weeks start on Sunday, as on GitHub.
func truncTo(bucket, ts string) string {
	return "(CASE WHEN " + bucket + "::text = 'week' THEN date_trunc('week', " + ts + " + interval '1 day') - interval '1 day' ELSE date_trunc(" + bucket + "::text, " + ts + ") END)"
}

// ChurnBucket is per-commit churn summed over a calendar period.
type ChurnBucket struct {
	Series  string    `json:"series"`
	At      time.Time `json:"at"`
	Commits int64     `json:"commits"`
	Added   int64     `json:"added"`
	Removed int64     `json:"removed"`
	NetCode int64     `json:"net_code"`
}

type ChurnSeries struct {
	Buckets []ChurnBucket `json:"buckets"`
	Done    int64         `json:"done"`
	Pending int64         `json:"pending"`
}

// Churn sums per-commit churn per bucket (day|week|month|quarter|year) for the given kinds
// (src, tests, vendor, docs, other). perCommit counts every non-merge commit, including those
// inside merged pull requests, as GitHub's code frequency does; otherwise each change of the main
// line counts once, a merge with its end result.
func (s *Store) Churn(ctx context.Context, project int64, bucket string, kinds []string, perCommit bool) (*ChurnSeries, error) {
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}
	which := "p.kind = 'commit'"
	if perCommit {
		which = authored
	}
	rows, err := s.DB.Query(ctx, `
SELECT so.series, `+truncTo("$2", "p.committed_at AT TIME ZONE 'UTC'")+` AT TIME ZONE 'UTC' b,
       count(DISTINCT p.id),
       COALESCE(sum(cs.lines_added) FILTER (WHERE kk.k = ANY($3)), 0)::bigint,
       COALESCE(sum(cs.lines_removed) FILTER (WHERE kk.k = ANY($3)), 0)::bigint,
       COALESCE(sum(cs.net_code) FILTER (WHERE kk.k = ANY($3)), 0)::bigint
  FROM churn_pairs p
  JOIN sources so ON so.id = p.source_id
  LEFT JOIN churn_stats cs ON cs.pair_id = p.id
  CROSS JOIN LATERAL (SELECT CASE WHEN cs.kind IN ('src', 'tests', 'vendor', 'docs') THEN cs.kind ELSE 'other' END k) kk
 WHERE p.source_id IN (`+src+`) AND so.project_id = $1 AND `+which+` AND p.status = 'done' AND p.committed_at IS NOT NULL
 GROUP BY 1, 2
 ORDER BY 2, 1`, project, bucket, kinds)
	if err != nil {
		return nil, err
	}
	out := &ChurnSeries{}
	out.Buckets, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (ChurnBucket, error) {
		var b ChurnBucket
		err := r.Scan(&b.Series, &b.At, &b.Commits, &b.Added, &b.Removed, &b.NetCode)
		return b, err
	})
	if err != nil {
		return nil, err
	}
	err = s.DB.QueryRow(ctx, `
SELECT count(*) FILTER (WHERE p.status = 'done'), count(*) FILTER (WHERE p.status = 'pending')
  FROM churn_pairs p JOIN sources so ON so.id = p.source_id
 WHERE p.source_id IN (`+src+`) AND so.project_id = $1 AND `+which, project).Scan(&out.Done, &out.Pending)
	return out, err
}

// ChurnStamp changes whenever a churn job of the project has ended; busy = one is running.
func (s *Store) ChurnStamp(ctx context.Context, project int64) (stamp string, busy bool, err error) {
	err = s.DB.QueryRow(ctx, `
SELECT COALESCE(max(j.finished_at)::text, ''), COALESCE(bool_or(j.status = 'running'), false)
  FROM sources so JOIN jobs j ON j.dedup_key = 'churn:' || so.id WHERE so.project_id = $1`, project).Scan(&stamp, &busy)
	return
}

// SpanDays is the time between the project's oldest and newest scanned snapshot.
func (s *Store) SpanDays(ctx context.Context, project int64) (days float64, err error) {
	err = s.DB.QueryRow(ctx, `
SELECT COALESCE(extract(epoch FROM max(sn.committed_at) - min(sn.committed_at)) / 86400, 0)::float8
  FROM snapshots sn JOIN sources so ON so.id = sn.source_id
 WHERE so.project_id = $1 AND sn.status = 'done'`, project).Scan(&days)
	return
}

// ChurnMyers is churn as `git log --numstat` counts it: every non-merge commit, moved files as
// removed and added, on the author's calendar day. With all kinds it equals GitHub's code
// frequency. NetCode holds added - removed lines.
func (s *Store) ChurnMyers(ctx context.Context, project int64, bucket string, kinds []string) (*ChurnSeries, error) {
	rows, err := s.DB.Query(ctx, `
SELECT so.series, `+truncTo("$2", "c.day::timestamp")+` AT TIME ZONE 'UTC' b, count(*),
       COALESCE(sum(f.a), 0)::bigint, COALESCE(sum(f.r), 0)::bigint, COALESCE(sum(f.a - f.r), 0)::bigint
  FROM commit_lines c JOIN sources so ON so.id = c.source_id
  LEFT JOIN (SELECT cs.source_id, cs.sha, sum(cs.added) a, sum(cs.removed) r FROM commit_files cs
              WHERE cs.source_id IN (SELECT id FROM sources WHERE project_id = $1) AND `+kindCase+` = ANY($3)
              GROUP BY 1, 2) f ON f.source_id = c.source_id AND f.sha = c.sha
 WHERE so.project_id = $1 GROUP BY 1, 2 ORDER BY 2, 1`, project, bucket, kinds)
	if err != nil {
		return nil, err
	}
	out := &ChurnSeries{}
	out.Buckets, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (ChurnBucket, error) {
		var b ChurnBucket
		err := r.Scan(&b.Series, &b.At, &b.Commits, &b.Added, &b.Removed, &b.NetCode)
		out.Done += b.Commits
		return b, err
	})
	return out, err
}

// ---------------------------------------------------------------- submit / refresh

type NewProject struct {
	URL, Host, Slug, Name string
	SizeKB                *int64
}

// CreateUserProject creates repo + unlisted project + default source and queues a sync.
// Returns the existing project when the canonical URL was submitted before.
func (s *Store) CreateUserProject(ctx context.Context, np NewProject) (id int64, created bool, err error) {
	err = pgx.BeginFunc(ctx, s.DB, func(tx pgx.Tx) error {
		if err := tx.QueryRow(ctx, `SELECT id FROM projects WHERE slug = $1`, np.Slug).Scan(&id); err == nil {
			return nil
		}
		var repoID int64
		if err := tx.QueryRow(ctx, `INSERT INTO repos (url, host, size_kb) VALUES ($1, $2, $3)
			ON CONFLICT (url) DO UPDATE SET size_kb = COALESCE(EXCLUDED.size_kb, repos.size_kb)
			RETURNING id`, np.URL, np.Host, np.SizeKB).Scan(&repoID); err != nil {
			return err
		}
		if err := tx.QueryRow(ctx, `INSERT INTO projects (slug, name) VALUES ($1, $2) RETURNING id`,
			np.Slug, np.Name).Scan(&id); err != nil {
			return err
		}
		var sourceID int64
		if err := tx.QueryRow(ctx, `INSERT INTO sources (project_id, repo_id) VALUES ($1, $2) RETURNING id`,
			id, repoID).Scan(&sourceID); err != nil {
			return err
		}
		created = true
		return enqueueSync(ctx, tx, sourceID)
	})
	return
}

func enqueueSync(ctx context.Context, tx pgx.Tx, sourceID int64) error {
	_, err := tx.Exec(ctx, `INSERT INTO jobs (type, payload, dedup_key, priority)
		VALUES ('sync_source', jsonb_build_object('source_id', $1::bigint), 'sync:' || $1, 500)
		ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING`, sourceID)
	return err
}

// Refresh queues a sync for every source of the project that is out of its cooldown.
// Returns how many were queued and when the next refresh is allowed.
func (s *Store) Refresh(ctx context.Context, project int64, cooldown time.Duration) (queued int64, next *time.Time, err error) {
	tag, err := s.DB.Exec(ctx, `
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'sync_source', jsonb_build_object('source_id', s.id), 'sync:' || s.id, 500
  FROM sources s
 WHERE s.project_id = $1 AND (s.last_checked_at IS NULL OR s.last_checked_at < now() - $2::interval)
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING`, project, cooldown.String())
	if err != nil {
		return 0, nil, err
	}
	err = s.DB.QueryRow(ctx, `SELECT max(last_checked_at) + $2::interval FROM sources WHERE project_id = $1`,
		project, cooldown.String()).Scan(&next)
	return tag.RowsAffected(), next, err
}

// ScheduleSyncs is the periodic sweep: curated sources every `curated`, user sources
// daily while someone viewed the project in the last 90 days.
func (s *Store) ScheduleSyncs(ctx context.Context, curated time.Duration) (int64, error) {
	tag, err := s.DB.Exec(ctx, `
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'sync_source', jsonb_build_object('source_id', s.id), 'sync:' || s.id, 500
  FROM sources s JOIN projects p ON p.id = s.project_id
 WHERE s.last_checked_at IS NULL
    OR (p.curated AND s.last_checked_at < now() - $1::interval)
    OR (NOT p.curated AND p.last_viewed_at > now() - interval '90 days'
        AND s.last_checked_at < now() - interval '24 hours')
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING`, curated.String())
	return tag.RowsAffected(), err
}

type JobStatus struct {
	Queued   int64           `json:"queued"`
	Running  int64           `json:"running"`
	Failed   int64           `json:"failed"`
	Progress json.RawMessage `json:"progress"` // of the running job, if any
	Position *int64          `json:"queue_position"`
}

// Jobs summarises jobs touching this project, plus where its next job sits in the global queue.
func (s *Store) Jobs(ctx context.Context, project int64) (*JobStatus, error) {
	var j JobStatus
	err := s.DB.QueryRow(ctx, `
WITH mine AS (
    SELECT j.* FROM jobs j
     WHERE (j.type IN ('sync_source', 'churn_source') AND (j.payload->>'source_id')::bigint IN (SELECT id FROM sources WHERE project_id = $1))
        OR (j.type = 'scan_snapshot' AND (j.payload->>'snapshot_id')::bigint IN
            (SELECT sn.id FROM snapshots sn JOIN sources so ON so.id = sn.source_id WHERE so.project_id = $1))
), first AS (
    SELECT priority, id FROM mine WHERE status = 'queued' ORDER BY priority DESC, id LIMIT 1
)
SELECT count(*) FILTER (WHERE status = 'queued'),
       count(*) FILTER (WHERE status = 'running'),
       count(*) FILTER (WHERE status = 'failed'),
       COALESCE((SELECT progress FROM mine WHERE status = 'running' LIMIT 1), 'null'),
       (SELECT count(*) FROM jobs q, first f WHERE q.status = 'queued'
           AND (q.priority > f.priority OR (q.priority = f.priority AND q.id < f.id)))
  FROM mine`, project).Scan(&j.Queued, &j.Running, &j.Failed, &j.Progress, &j.Position)
	if j.Queued == 0 {
		j.Position = nil
	}
	return &j, err
}

// ReleaseSnapshot is a counted release of a listed project, for the sitemap.
type ReleaseSnapshot struct {
	ID int64
	At time.Time
}

// ReleaseSnapshots lists the counted releases and HEADs of listed projects, newest first.
func (s *Store) ReleaseSnapshots(ctx context.Context, limit int) ([]ReleaseSnapshot, error) {
	rows, err := s.DB.Query(ctx, `
SELECT sn.id, sn.committed_at
  FROM snapshots sn JOIN sources so ON so.id = sn.source_id JOIN projects p ON p.id = so.project_id
 WHERE p.listed AND sn.status = 'done' AND sn.kind IN ('tag', 'head') AND sn.committed_at IS NOT NULL
 ORDER BY sn.committed_at DESC LIMIT $1`, limit)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (ReleaseSnapshot, error) {
		var x ReleaseSnapshot
		err := r.Scan(&x.ID, &x.At)
		return x, err
	})
}
