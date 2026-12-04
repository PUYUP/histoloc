-- How many lines of the block hold something to read, i.e. not just brackets and blanks. Only
-- known for the files that are likely to be shown (scanner/src/jobs.rs, read_old_blocks).
ALTER TABLE file_ages ADD COLUMN block_code int;

UPDATE sources SET life_head = NULL WHERE life_head IS NOT NULL;
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND life_ver > 0
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
