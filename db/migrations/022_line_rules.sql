-- Line rules 2: every file as git counts it, told apart in code, comment, blank and text lines.
-- A source moves to them when its line_rules is set to 2 and it is scanned and churned again;
-- the memo keeps results per rules (ver), so sources on rules 1 are not affected.
ALTER TABLE sources ADD COLUMN IF NOT EXISTS line_rules int NOT NULL DEFAULT 1;
ALTER TABLE snapshot_stats ADD COLUMN IF NOT EXISTS text bigint NOT NULL DEFAULT 0;
ALTER TABLE churn_stats ADD COLUMN IF NOT EXISTS net_text bigint NOT NULL DEFAULT 0;
-- rules 2 keep a blob under the key its name gives; the language follows from the content
ALTER TABLE blob_stats ADD COLUMN IF NOT EXISTS text bigint NOT NULL DEFAULT 0;
ALTER TABLE blob_stats ADD COLUMN IF NOT EXISTS detected text;
