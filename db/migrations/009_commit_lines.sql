-- Lines per commit counted the way `git log --numstat` (Myers) does: every non-merge commit of
-- the branch, all files whatever their language, a moved file = removed + added. Dates are the
-- author's own calendar day. This reproduces GitHub's code frequency exactly.
CREATE TABLE commit_lines (
    source_id bigint NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    sha       bytea NOT NULL,
    day       date NOT NULL,
    added     bigint NOT NULL,
    removed   bigint NOT NULL,
    PRIMARY KEY (source_id, sha)
);

-- true once commit_lines is complete; small repositories only (see myers_source in jobs.rs)
ALTER TABLE sources ADD COLUMN myers boolean NOT NULL DEFAULT false;
