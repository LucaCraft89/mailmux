-- Messages the mail server lists but cannot hand over, asked for again later.
CREATE TABLE left_out (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    remote_id  text NOT NULL,
    -- Its folders and flags, as the provider gave them.
    message    jsonb NOT NULL,
    tries      int NOT NULL DEFAULT 1,
    next_try   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, remote_id)
);
CREATE INDEX left_out_user ON left_out (user_id);

ALTER TABLE left_out ENABLE ROW LEVEL SECURITY;
ALTER TABLE left_out FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON left_out
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
