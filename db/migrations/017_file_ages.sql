-- Today's source and test lines per file and month they were written in (UTC), with the longest
-- run of neighbouring lines from one commit of that month, to have something to point at.
-- Describes the tree of sources.life_head, like line_births (scanner/src/life.rs, file_ages).
CREATE TABLE file_ages (
    source_id   bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path        text NOT NULL,
    month       date NOT NULL,       -- first day of the month
    lines       int NOT NULL,
    block_start int NOT NULL,        -- line number, from 1
    block_lines int NOT NULL,
    block_sha   bytea NOT NULL,
    PRIMARY KEY (source_id, path, month)
);

-- the replay runs again once, on what is stored already
UPDATE sources SET life_head = NULL WHERE life_head IS NOT NULL;
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND life_ver > 0
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
