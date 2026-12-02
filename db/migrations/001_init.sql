-- histoloc schema v1
-- Ownership:
--   api (Go)      writes: repos, projects, sources, jobs (insert), projects.last_viewed_at
--   scanner (Rust) writes: snapshots, snapshot_stats, blob_stats, tree_stats, jobs (status/progress),
--                          repos.default_branch, sources.last_checked_at/last_error

CREATE TABLE repos (
    id              bigserial PRIMARY KEY,
    url             text NOT NULL UNIQUE,          -- canonical https URL, e.g. https://github.com/laravel/framework.git
    host            text NOT NULL,
    default_branch  text,
    size_kb         bigint,                        -- from host API when available
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE projects (
    id              bigserial PRIMARY KEY,
    slug            text NOT NULL UNIQUE,          -- e.g. "laravel" or "github.com/user/repo"
    name            text NOT NULL,
    description     text NOT NULL DEFAULT '',
    curated         boolean NOT NULL DEFAULT false,
    listed          boolean NOT NULL DEFAULT false,
    created_at      timestamptz NOT NULL DEFAULT now(),
    last_viewed_at  timestamptz NOT NULL DEFAULT now()
);

-- A project is assembled from one or more sources (repo + path + tag filter).
-- Example: Laravel 1-3 lives in laravel/laravel under system/ or laravel/; Laravel 4+ in laravel/framework.
CREATE TABLE sources (
    id              bigserial PRIMARY KEY,
    project_id      bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    repo_id         bigint NOT NULL REFERENCES repos(id),
    series          text NOT NULL DEFAULT 'main',
    path_prefixes   text[] NOT NULL DEFAULT '{""}',   -- first prefix that exists in a snapshot wins; "" = repo root
    component_root  text NOT NULL DEFAULT '',          -- dir whose children are "components", e.g. src/Illuminate
    tag_pattern     text,                              -- regex on tag name; NULL = all tags, '' = no tags
    max_tags        int NOT NULL DEFAULT 3000,         -- 0 = unlimited (curated only)
    include_head    boolean NOT NULL DEFAULT true,
    sample_daily    boolean NOT NULL DEFAULT true,     -- last first-parent commit per UTC day
    sample_since    date,
    sample_until    date,
    priority        int NOT NULL DEFAULT 0,            -- added to job priority; heavy repos negative
    last_checked_at timestamptz,
    last_error      text,
    UNIQUE (project_id, repo_id, series)
);

CREATE TABLE snapshots (
    id              bigserial PRIMARY KEY,
    source_id       bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    kind            text NOT NULL CHECK (kind IN ('tag', 'head', 'daily')),
    ref_name        text NOT NULL,                     -- tag name, 'HEAD', or 'YYYY-MM-DD'
    commit_sha      bytea NOT NULL,
    committed_at    timestamptz,
    v_major         int,
    v_minor         int,
    v_patch         int,
    prerelease      boolean NOT NULL DEFAULT false,
    status          text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'skipped', 'failed')),
    scanned_at      timestamptz,
    scan_ms         int,
    metrics         jsonb,
    error           text,
    UNIQUE (source_id, kind, ref_name)
);
CREATE INDEX snapshots_source_time ON snapshots (source_id, committed_at);

CREATE TABLE snapshot_stats (
    snapshot_id     bigint NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
    component       text NOT NULL,
    kind            text NOT NULL,                     -- src, tests, vendor, docs, examples, generated
    language        text NOT NULL,
    files           bigint NOT NULL,
    code            bigint NOT NULL,
    comment         bigint NOT NULL,
    blank           bigint NOT NULL,
    PRIMARY KEY (snapshot_id, component, kind, language)
);

-- Content-addressed memo, shared across ALL repos (forks reuse it for free).
-- ver = counting engine + classification rules version; bump it to force recount.
CREATE TABLE blob_stats (
    sha             bytea NOT NULL,
    language        text NOT NULL,
    ver             int NOT NULL,
    code            bigint NOT NULL,
    comment         bigint NOT NULL,
    blank           bigint NOT NULL,
    bytes           bigint NOT NULL,
    PRIMARY KEY (sha, language, ver)
);

-- Aggregate of everything under a tree, classified relative to that tree.
-- stats = [[language, kind, files, code, comment, blank], ...]
CREATE TABLE tree_stats (
    sha             bytea NOT NULL,
    ver             int NOT NULL,
    stats           jsonb NOT NULL,
    PRIMARY KEY (sha, ver)
);

CREATE TABLE jobs (
    id              bigserial PRIMARY KEY,
    type            text NOT NULL,                     -- sync_source | scan_snapshot
    payload         jsonb NOT NULL,
    dedup_key       text NOT NULL,
    priority        int NOT NULL DEFAULT 0,            -- higher runs first
    status          text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'done', 'failed')),
    attempts        int NOT NULL DEFAULT 0,
    max_attempts    int NOT NULL DEFAULT 3,
    run_after       timestamptz NOT NULL DEFAULT now(),
    locked_by       text,
    progress        jsonb,
    error           text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    started_at      timestamptz,
    finished_at     timestamptz
);
-- one active job per dedup_key: many users clicking "refresh" share one job
CREATE UNIQUE INDEX jobs_active_dedup ON jobs (dedup_key) WHERE status IN ('queued', 'running');
CREATE INDEX jobs_claim ON jobs (priority DESC, id) WHERE status = 'queued';

CREATE FUNCTION jobs_notify() RETURNS trigger AS $$
BEGIN
    PERFORM pg_notify('histoloc_jobs', NEW.id::text);
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER jobs_after_insert AFTER INSERT ON jobs
    FOR EACH ROW EXECUTE FUNCTION jobs_notify();

-- all | first_per_major | last_per_major (applied after tag_pattern)
ALTER TABLE sources ADD COLUMN tag_select text NOT NULL DEFAULT 'all'
    CHECK (tag_select IN ('all', 'first_per_major', 'last_per_major'));
