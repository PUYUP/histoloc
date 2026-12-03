-- AI tools a commit credits: as author, co-author (Co-authored-by) or in another trailer
-- (Assisted-by, Amp-Thread-ID, ...). Names as in git::ai_tool: claude, amp, cursor, copilot, ...
-- Only what commits say; work done with AI without saying so cannot be seen.
ALTER TABLE churn_pairs ADD COLUMN ai_tools text[] NOT NULL DEFAULT '{}';

-- filled in by the next churn job of every source
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 600 + priority
  FROM sources WHERE churn AND last_checked_at IS NOT NULL
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
