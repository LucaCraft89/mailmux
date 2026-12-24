-- Calls a rule makes to another server when mail arrives. They wait here
-- until that server takes them, or for about 15 hours.
CREATE TABLE webhook_queue (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    rule_id     uuid NOT NULL REFERENCES rules(id) ON DELETE CASCADE,
    url         text NOT NULL,
    payload     jsonb NOT NULL,
    attempts    integer NOT NULL DEFAULT 0,
    next_at     timestamptz NOT NULL DEFAULT now(),
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX webhook_queue_due ON webhook_queue (next_at);
CREATE INDEX webhook_queue_user ON webhook_queue (user_id);

ALTER TABLE webhook_queue ENABLE ROW LEVEL SECURITY;
ALTER TABLE webhook_queue FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON webhook_queue
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');

-- Why the last call failed: a status code, or a word. NULL: it did not.
ALTER TABLE rules ADD COLUMN webhook_error text;
