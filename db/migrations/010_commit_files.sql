-- Myers counts per file, so that contributors, hotspots and the file filter can use them too.
-- commit_lines keeps the day and the totals of every commit, also of those that change nothing.
CREATE TABLE commit_files (
    source_id bigint NOT NULL,
    sha       bytea NOT NULL,
    path      text NOT NULL,
    component text NOT NULL,
    kind      text NOT NULL,
    language  text NOT NULL,
    status    char(1) NOT NULL CHECK (status IN ('A', 'D', 'M')),
    added     bigint NOT NULL,   -- 0 for binary files
    removed   bigint NOT NULL,
    PRIMARY KEY (source_id, sha, path),
    FOREIGN KEY (source_id, sha) REFERENCES commit_lines (source_id, sha) ON DELETE CASCADE
);

-- count again, this time per file (small repositories only, seconds each)
DELETE FROM commit_lines;
UPDATE sources SET myers = false WHERE myers;
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND last_checked_at IS NOT NULL
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
