-- Sent messages the user wants to hear about when nobody answers.
CREATE TABLE follow_ups (
    id             uuid PRIMARY KEY,
    user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id     uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    -- Not messages.id: the sent copy may only arrive with a later sync.
    message_id_hdr text NOT NULL,
    subject        text NOT NULL,
    recipients     text[] NOT NULL,
    sent_at        timestamptz NOT NULL DEFAULT now(),
    due            timestamptz NOT NULL,
    -- When it came up without an answer.
    raised_at      timestamptz
);
CREATE INDEX follow_ups_due ON follow_ups (due) WHERE raised_at IS NULL;
CREATE INDEX follow_ups_user ON follow_ups (user_id);

ALTER TABLE follow_ups ENABLE ROW LEVEL SECURITY;
ALTER TABLE follow_ups FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON follow_ups
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
