-- First line of the commit message, for the lists behind the activity charts. Read from the
-- mirror together with the authors, so nothing is downloaded for it.
ALTER TABLE churn_pairs ADD COLUMN title text;

INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600
  FROM sources WHERE churn AND churn_since IS NULL AND last_checked_at IS NOT NULL
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
