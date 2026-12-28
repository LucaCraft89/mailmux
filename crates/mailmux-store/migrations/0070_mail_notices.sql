-- New messages to notify about, for apps that show whom they are from.
CREATE TABLE mail_notices (
    message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- A rule notifies about it whatever the hour and the folder.
    loud       boolean NOT NULL,
    -- When its notification went out; null while quiet hours hold it back.
    shown_at   timestamptz
);
CREATE INDEX mail_notices_user ON mail_notices (user_id, shown_at);

ALTER TABLE mail_notices ENABLE ROW LEVEL SECURITY;
ALTER TABLE mail_notices FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON mail_notices
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
