-- .inc files were all called Bitbake. Their language now comes from their content
-- (scanner/src/classify.rs, include_language): forget the folders that contain one, and count the
-- affected snapshots and changes again. The old numbers stay on show meanwhile.
DELETE FROM tree_stats WHERE stats::text LIKE '%"Bitbake"%';

INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'scan_snapshot', jsonb_build_object('snapshot_id', sn.id, 'again', true), 'scan:' || sn.id, so.priority + 90
  FROM snapshots sn JOIN sources so ON so.id = sn.source_id
 WHERE sn.status = 'done' AND EXISTS (SELECT 1 FROM snapshot_stats st WHERE st.snapshot_id = sn.id AND st.language = 'Bitbake')
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;

UPDATE churn_pairs SET status = 'pending' WHERE status = 'done' AND id IN (SELECT pair_id FROM churn_stats WHERE language = 'Bitbake');
INSERT INTO jobs (type, payload, dedup_key, priority)
SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 150 + priority
  FROM sources WHERE id IN (SELECT source_id FROM churn_pairs WHERE status = 'pending')
ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING;
