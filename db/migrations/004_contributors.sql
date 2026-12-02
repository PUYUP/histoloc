-- Contributors and hotspots, derived from per-commit churn.
-- author_key = lower-cased author email after the repo's .mailmap. It never leaves the
-- database: the API exposes names and an opaque hash only.

ALTER TABLE churn_pairs
    ADD COLUMN author_key     text,
    ADD COLUMN author_name    text,
    ADD COLUMN author_bot     boolean NOT NULL DEFAULT false,
    ADD COLUMN coauthor_keys  text[] NOT NULL DEFAULT '{}',
    ADD COLUMN coauthor_names text[] NOT NULL DEFAULT '{}';
CREATE INDEX churn_pairs_author ON churn_pairs (source_id, author_key) WHERE kind = 'commit';

-- per file per commit (commit pairs only): what hotspots are made of
CREATE TABLE churn_files (
    pair_id       bigint NOT NULL REFERENCES churn_pairs(id) ON DELETE CASCADE,
    path          text NOT NULL,                 -- relative to the source prefix
    component     text NOT NULL,
    kind          text NOT NULL,
    language      text NOT NULL,
    status        char(1) NOT NULL CHECK (status IN ('A', 'D', 'M', 'R')),  -- R = moved here unchanged
    lines_added   bigint NOT NULL,
    lines_removed bigint NOT NULL,
    PRIMARY KEY (pair_id, path)
);
CREATE INDEX churn_files_path ON churn_files (path);

-- recompute commit churn once so every commit gets its file rows (diffs come from the memo)
UPDATE churn_pairs SET status = 'pending' WHERE kind = 'commit';
