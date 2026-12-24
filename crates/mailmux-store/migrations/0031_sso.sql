-- The account at an OpenID Connect identity provider a user signs in with,
-- one per user. Read before the user is known, so like users and sessions
-- it has no row-level security.
CREATE TABLE sso_links (
    user_id      uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    issuer       text NOT NULL,
    subject      text NOT NULL,
    -- What the provider calls the account; only to show.
    name         text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz,
    UNIQUE (issuer, subject)
);
