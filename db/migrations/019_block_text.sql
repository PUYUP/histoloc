-- The first lines of the block, to show them on the page. Only for blocks that are at least a year
-- old in files that were read (see 018).
ALTER TABLE file_ages ADD COLUMN block_text text;

UPDATE sources SET life_head = NULL WHERE life_head IS NOT NULL;
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND life_ver > 0
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
