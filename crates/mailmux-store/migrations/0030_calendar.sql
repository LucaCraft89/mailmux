-- The CalDAV calendar events from mail are added to, one per user.
-- `calendars` is what the server offered at sign-in: [{"url","name"}].
-- `password_enc` is encrypted with the user's data key.
CREATE TABLE calendar_targets (
    user_id      uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    url          text NOT NULL,
    username     text NOT NULL,
    password_enc bytea NOT NULL,
    calendars    jsonb NOT NULL,
    calendar     text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE calendar_targets ENABLE ROW LEVEL SECURITY;
ALTER TABLE calendar_targets FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON calendar_targets
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
