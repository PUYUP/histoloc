-- Code lines added / removed per commit: only lines read as code, never comments, blank lines or text.
-- A line both versions keep counts when its class changes, so code_added - code_removed = net_code.
ALTER TABLE churn_stats ADD COLUMN IF NOT EXISTS code_added bigint NOT NULL DEFAULT 0;
ALTER TABLE churn_stats ADD COLUMN IF NOT EXISTS code_removed bigint NOT NULL DEFAULT 0;

-- content-addressed like blob_diff, but per language key: the classes of a line depend on its reader.
-- ver = memo version of the readers * 100 + version of the code diff.
CREATE TABLE IF NOT EXISTS blob_code_diff (
    old_sha  bytea NOT NULL,
    new_sha  bytea NOT NULL,
    lang     text NOT NULL,
    ver      int NOT NULL,
    added    bigint NOT NULL,
    removed  bigint NOT NULL,
    PRIMARY KEY (old_sha, new_sha, lang, ver)
);
