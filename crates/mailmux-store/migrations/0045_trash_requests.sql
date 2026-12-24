-- Mail an assistant asks to move to Trash, until the user decides. By
-- message, so that one arriving meanwhile is not taken along. Goes with the
-- assistant.
CREATE TABLE trash_requests (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    agent_id    uuid NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    message_ids uuid[] NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX trash_requests_user ON trash_requests (user_id, created_at);

ALTER TABLE trash_requests ENABLE ROW LEVEL SECURITY;
ALTER TABLE trash_requests FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON trash_requests
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
