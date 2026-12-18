-- Server-wide settings set in the admin UI (no RLS: not per-user data).
-- Secrets go in secret_enc, encrypted with the server's system data key.
CREATE TABLE settings (
    key        text PRIMARY KEY,
    value      jsonb NOT NULL DEFAULT '{}',
    secret_enc bytea,
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Pending OAuth authorisations (state -> PKCE verifier). Short-lived.
CREATE TABLE oauth_states (
    state          text PRIMARY KEY,
    user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider       text NOT NULL,
    pkce_verifier  text NOT NULL,
    redirect_after text,
    created_at     timestamptz NOT NULL DEFAULT now()
);
