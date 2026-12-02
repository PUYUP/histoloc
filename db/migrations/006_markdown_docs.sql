-- Markdown and MDX files are docs, wherever they are, unless a directory rule (vendor, tests,
-- examples, ...) already gave them another kind. Same rule as classify::report_kind.
-- The memo tables keep the old kinds on purpose: the rule is applied when stats are reported.

ALTER TABLE sources ADD COLUMN markdown_docs boolean NOT NULL DEFAULT true;

-- Re-label the stored stats of one source; gives the same rows as a rescan, without one.
CREATE FUNCTION move_markdown_to_docs(src bigint) RETURNS void AS $$
    WITH moved AS (
        DELETE FROM snapshot_stats st USING snapshots sn
         WHERE sn.id = st.snapshot_id AND sn.source_id = src
           AND st.kind = 'src' AND st.language IN ('Markdown', 'MDX')
        RETURNING st.*)
    INSERT INTO snapshot_stats AS t (snapshot_id, component, kind, language, files, code, comment, blank)
    SELECT snapshot_id, component, 'docs', language, files, code, comment, blank FROM moved
    ON CONFLICT (snapshot_id, component, kind, language) DO UPDATE
       SET files = t.files + EXCLUDED.files, code = t.code + EXCLUDED.code,
           comment = t.comment + EXCLUDED.comment, blank = t.blank + EXCLUDED.blank;

    WITH moved AS (
        DELETE FROM churn_stats cs USING churn_pairs p
         WHERE p.id = cs.pair_id AND p.source_id = src
           AND cs.kind = 'src' AND cs.language IN ('Markdown', 'MDX')
        RETURNING cs.*)
    INSERT INTO churn_stats AS t (pair_id, component, kind, language, files_added, files_removed, files_modified,
                                  files_moved, lines_added, lines_removed, net_code, net_comment, net_blank)
    SELECT pair_id, component, 'docs', language, files_added, files_removed, files_modified,
           files_moved, lines_added, lines_removed, net_code, net_comment, net_blank FROM moved
    ON CONFLICT (pair_id, component, kind, language) DO UPDATE
       SET files_added = t.files_added + EXCLUDED.files_added,
           files_removed = t.files_removed + EXCLUDED.files_removed,
           files_modified = t.files_modified + EXCLUDED.files_modified,
           files_moved = t.files_moved + EXCLUDED.files_moved,
           lines_added = t.lines_added + EXCLUDED.lines_added,
           lines_removed = t.lines_removed + EXCLUDED.lines_removed,
           net_code = t.net_code + EXCLUDED.net_code,
           net_comment = t.net_comment + EXCLUDED.net_comment,
           net_blank = t.net_blank + EXCLUDED.net_blank;

    UPDATE churn_files cf SET kind = 'docs'
      FROM churn_pairs p
     WHERE p.id = cf.pair_id AND p.source_id = src
       AND cf.kind = 'src' AND cf.language IN ('Markdown', 'MDX');
$$ LANGUAGE sql;

-- Chromium stays on the old rule for now, for old and new snapshots alike. To switch it on:
--   UPDATE sources SET markdown_docs = true WHERE id = <id>; SELECT move_markdown_to_docs(<id>);
UPDATE sources SET markdown_docs = false
 WHERE repo_id IN (SELECT id FROM repos WHERE url = 'https://github.com/chromium/chromium.git');

SELECT move_markdown_to_docs(id) FROM sources WHERE markdown_docs;
