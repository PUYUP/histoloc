-- Names files had before they were moved, and the name they have now (or had last), from the
-- renames git finds (commit_edits). A name that is in use again today is not listed.
-- Filled together with the life of lines (scanner/src/life.rs, current_names).
CREATE TABLE file_names (
    source_id bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path      text NOT NULL,
    now_path  text NOT NULL,
    PRIMARY KEY (source_id, path)
);
CREATE INDEX file_names_now ON file_names (source_id, now_path);

-- the replay runs again once, on what is stored already
UPDATE sources SET life_head = NULL WHERE life_head IS NOT NULL;
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND life_ver > 0
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
