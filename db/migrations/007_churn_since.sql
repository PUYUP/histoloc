-- How far back churn goes (commits, snapshot comparisons, contributors, hotspots). NULL = all
-- history. Moving it to an earlier date only adds the missing commits; nothing is recomputed.
-- For repositories whose full history is too much to download at once, e.g. Chromium, year by year:
--   UPDATE sources SET churn = true, churn_since = '2025-12-02' WHERE id = <id>;
-- and after the next refresh has finished, the same with '2024-12-02', and so on.
ALTER TABLE sources ADD COLUMN churn_since date;
