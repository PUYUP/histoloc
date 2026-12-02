-- Churn: lines added / removed between two commits.
--   commit : every first-parent commit vs its first parent (merge = the whole merged PR)
--   prev   : a snapshot vs the previous one (daily vs previous day, tag vs previous version of the same major)
--   major  : first stable release of a major vs the first stable release of the previous major
-- Lines added/removed come from a line diff (like `git diff --numstat`); net_* are exact
-- tokei deltas (new - old) per category. Files moved unchanged (same blob sha) count as moved, 0 lines.

-- Needs a blobless mirror of the repository (all commits + trees). Too big for Chromium.
ALTER TABLE sources ADD COLUMN churn boolean NOT NULL DEFAULT true;
UPDATE sources SET churn = false
 WHERE repo_id IN (SELECT id FROM repos WHERE url = 'https://github.com/chromium/chromium.git');

-- content-addressed diff memo, shared across repos like blob_stats
CREATE TABLE blob_diff (
    old_sha     bytea NOT NULL,
    new_sha     bytea NOT NULL,
    ver         int NOT NULL,
    added       bigint NOT NULL,
    removed     bigint NOT NULL,
    PRIMARY KEY (old_sha, new_sha, ver)
);

CREATE TABLE churn_pairs (
    id               bigserial PRIMARY KEY,
    source_id        bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    kind             text NOT NULL CHECK (kind IN ('commit', 'prev', 'major')),
    new_sha          bytea NOT NULL,
    base_sha         bytea NOT NULL,                -- '\x' = empty tree (root commit)
    snapshot_id      bigint REFERENCES snapshots(id) ON DELETE CASCADE,
    base_snapshot_id bigint REFERENCES snapshots(id) ON DELETE SET NULL,
    committed_at     timestamptz,
    status           text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'failed')),
    error            text,
    UNIQUE NULLS NOT DISTINCT (source_id, kind, snapshot_id, new_sha, base_sha)
);
CREATE INDEX churn_pairs_work ON churn_pairs (source_id, status);
CREATE INDEX churn_pairs_snapshot ON churn_pairs (snapshot_id);
CREATE INDEX churn_pairs_time ON churn_pairs (source_id, kind, committed_at);

CREATE TABLE churn_stats (
    pair_id        bigint NOT NULL REFERENCES churn_pairs(id) ON DELETE CASCADE,
    component      text NOT NULL,
    kind           text NOT NULL,
    language       text NOT NULL,
    files_added    int NOT NULL,
    files_removed  int NOT NULL,
    files_modified int NOT NULL,
    files_moved    int NOT NULL,
    lines_added    bigint NOT NULL,
    lines_removed  bigint NOT NULL,
    net_code       bigint NOT NULL,
    net_comment    bigint NOT NULL,
    net_blank      bigint NOT NULL,
    PRIMARY KEY (pair_id, component, kind, language)
);
