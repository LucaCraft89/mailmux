-- Assistants that signed in with OAuth: a short-lived key in `token_hash`,
-- renewed with a refresh token that changes each time it is used.
ALTER TABLE agents
    -- When the key stops working; null for a key made by hand.
    ADD COLUMN expires_at        timestamptz,
    ADD COLUMN client_id         text,
    ADD COLUMN refresh_hash      bytea UNIQUE,
    -- The one before, to notice a stolen one being used.
    ADD COLUMN prev_refresh_hash bytea UNIQUE,
    ADD COLUMN refreshed_at      timestamptz;
