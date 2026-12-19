-- Messages waiting to be sent: "undo send" delays and scheduled sends.
-- The content (a send request: recipients, subject, body) is encrypted with
-- the user's data key. A row is deleted once the provider accepted it.
CREATE TABLE outbox (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id  uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    content_enc bytea NOT NULL,
    send_at     timestamptz NOT NULL,
    -- pending: waiting for send_at; sending: claimed by the sender;
    -- failed: gave up or interrupted, waiting for the user.
    status      text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sending', 'failed')),
    attempts    integer NOT NULL DEFAULT 0,
    last_error  text,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX outbox_due ON outbox (send_at) WHERE status = 'pending';
CREATE INDEX outbox_user ON outbox (user_id, send_at);

ALTER TABLE outbox ENABLE ROW LEVEL SECURITY;
ALTER TABLE outbox FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON outbox
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
