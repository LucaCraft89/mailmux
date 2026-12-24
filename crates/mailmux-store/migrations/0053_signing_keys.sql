-- OpenPGP keys of people who sign their mail, looked up when the user asks.
CREATE TABLE signing_keys (
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    address     text NOT NULL,
    fingerprint text NOT NULL,
    key         bytea NOT NULL,
    -- 'domain' (the address's own) or 'keyserver'
    source      text NOT NULL,
    checked_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, address, fingerprint)
);
CREATE INDEX signing_keys_checked ON signing_keys (checked_at);

ALTER TABLE signing_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE signing_keys FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON signing_keys
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
