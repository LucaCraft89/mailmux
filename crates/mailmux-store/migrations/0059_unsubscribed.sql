-- Newsletters the user asked to stop, to show which of them still write.
CREATE TABLE unsubscribed (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    address    text NOT NULL,
    at         timestamptz NOT NULL DEFAULT now(),
    -- The sender took the request; else the user went on in a mail or on a
    -- web page.
    accepted   boolean NOT NULL,
    PRIMARY KEY (account_id, address)
);

ALTER TABLE unsubscribed ENABLE ROW LEVEL SECURITY;
ALTER TABLE unsubscribed FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON unsubscribed
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
