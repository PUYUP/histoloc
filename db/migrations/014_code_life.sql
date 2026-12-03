-- How long lines live (scanner/src/life.rs). For every source up to 100,000 commits.

-- What each commit did to its files, as line ranges without content, so that the history can be
-- replayed without downloading it again. parent 0 = first parent (or nothing, for a root commit);
-- for further parents of a merge only the files the merge changed compared with the first.
CREATE TABLE commit_edits (
    source_id bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    sha       bytea NOT NULL,
    parent    smallint NOT NULL,
    edits     text NOT NULL,
    PRIMARY KEY (source_id, sha, parent)
);

-- Source and test lines a commit brought to the branch ...
CREATE TABLE line_births (
    source_id bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    sha       bytea NOT NULL,
    day       date NOT NULL,      -- of the commit that wrote them, UTC
    lines     bigint NOT NULL,
    PRIMARY KEY (source_id, sha)
);
-- ... and how many of them were gone after so many days. What is left is alive at life_day.
CREATE TABLE line_deaths (
    source_id bigint NOT NULL,
    sha       bytea NOT NULL,
    age       int NOT NULL,
    lines     bigint NOT NULL,
    PRIMARY KEY (source_id, sha, age),
    FOREIGN KEY (source_id, sha) REFERENCES line_births (source_id, sha) ON DELETE CASCADE
);

ALTER TABLE sources
    ADD COLUMN life_head bytea,   -- branch head the two tables describe, NULL = not computed
    ADD COLUMN life_day  date,    -- day of that commit
    ADD COLUMN life_ver  int NOT NULL DEFAULT 0;

INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND last_checked_at IS NOT NULL
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
