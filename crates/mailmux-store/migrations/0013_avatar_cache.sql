-- Sender pictures fetched from public sources (BIMI, Gravatar, site icons),
-- shared by all users: the data is public and keyed by address or domain.
-- A row with png NULL remembers that nothing was found.
CREATE TABLE avatar_cache (
    key        text PRIMARY KEY,
    source     text,
    png        bytea,
    fetched_at timestamptz NOT NULL DEFAULT now()
);
