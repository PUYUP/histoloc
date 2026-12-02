-- People statistics must not credit merge commits: in a merge-commit workflow the
-- person who clicked "merge" would get every merged PR (laravel/framework: 3,697 merges
-- on the first-parent chain; 840 distinct authors there vs 4,910 overall).
--   commit : first-parent commits (project-level churn timeline, merges included)
--   side   : non-merge commits that reached the branch through a merge, vs their own parent
-- Contributors / activity / hotspots use (commit AND NOT is_merge) + side.

ALTER TABLE churn_pairs DROP CONSTRAINT churn_pairs_kind_check;
ALTER TABLE churn_pairs ADD CONSTRAINT churn_pairs_kind_check CHECK (kind IN ('commit', 'side', 'prev', 'major'));
ALTER TABLE churn_pairs ADD COLUMN is_merge boolean NOT NULL DEFAULT false;
CREATE INDEX churn_pairs_people ON churn_pairs (source_id, committed_at) WHERE kind IN ('commit', 'side');
