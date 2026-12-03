-- GitHub account of a contributor, as reported by GitHub for commits of that person.
-- login NULL = looked up, but GitHub links none of the sampled commits to an account.
-- Keyed per project because author_key is derived from names and only unique within one.
CREATE TABLE github_accounts (
    project_id  bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    author_key  text NOT NULL,
    login       text,
    checked_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, author_key)
);
