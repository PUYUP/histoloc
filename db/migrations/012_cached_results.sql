-- Results of slow statistics queries, kept over restarts of the API (api/internal/server/cache.go).
-- Everything here can be computed again; it may be emptied at any time.
CREATE TABLE cached_results (
    key          text PRIMARY KEY,
    project_id   bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    type         text NOT NULL,          -- which Go type body holds
    body         bytea NOT NULL,
    stamp        text NOT NULL,          -- state of the data it was computed from
    build        text NOT NULL,          -- program that computed it
    computed_at  timestamptz NOT NULL
);
CREATE INDEX cached_results_age ON cached_results (computed_at);
