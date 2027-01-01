-- Messages the user sent with a picture that shows when they are opened.
-- Who or what loaded it is not kept beyond the kind of program.
CREATE TABLE sent_tracking (
    token          text PRIMARY KEY,
    user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- Not messages.id: the sent copy may only arrive with a later sync.
    message_id_hdr text NOT NULL,
    sent_at        timestamptz NOT NULL DEFAULT now(),
    opened_at      timestamptz,
    last_opened_at timestamptz,
    opened_by      text,
    opens          integer NOT NULL DEFAULT 0,
    -- Loaded by a program on its own, which says nothing about a reader.
    auto_at        timestamptz,
    auto_by        text
);
CREATE INDEX sent_tracking_message ON sent_tracking (user_id, message_id_hdr);

ALTER TABLE sent_tracking ENABLE ROW LEVEL SECURITY;
ALTER TABLE sent_tracking FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON sent_tracking
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
