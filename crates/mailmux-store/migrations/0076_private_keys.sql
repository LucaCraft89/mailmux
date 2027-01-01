-- The user's own OpenPGP keys, to read mail encrypted to them. key_enc is
-- the key without its passphrase, encrypted with the user's data key.
CREATE TABLE private_keys (
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    fingerprint text NOT NULL,
    addresses   text[] NOT NULL,
    public_key  text NOT NULL,
    key_enc     bytea NOT NULL,
    made_at     timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, fingerprint)
);

ALTER TABLE private_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE private_keys FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON private_keys
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
