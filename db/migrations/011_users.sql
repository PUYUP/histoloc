-- Sign-in with GitHub / GitLab. Only public profile data is kept: no email, no access token.
CREATE TABLE users (
    id          bigserial PRIMARY KEY,
    created_at  timestamptz NOT NULL DEFAULT now()
);

-- one account per provider and user; provider_id never changes, the login can
CREATE TABLE identities (
    provider    text NOT NULL CHECK (provider IN ('github', 'gitlab')),
    provider_id text NOT NULL,
    user_id     bigint NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    login       text NOT NULL,
    name        text NOT NULL DEFAULT '',
    avatar_url  text NOT NULL DEFAULT '',
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, provider_id),
    UNIQUE (user_id, provider)
);
-- not unique: a login can be given up and taken by someone else before we hear of it
CREATE INDEX identities_login ON identities (provider, lower(login));

-- only a hash of the cookie is stored
CREATE TABLE sessions (
    token_hash  bytea PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL
);
CREATE INDEX sessions_user ON sessions (user_id);

CREATE TABLE submissions (
    user_id     bigint NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id  bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, project_id)
);
