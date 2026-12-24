-- Adding events from new mail without being asked, when `auto` is on.
-- `error` is why that last failed (an API error code), null when it works.
ALTER TABLE calendar_targets
    ADD COLUMN auto boolean NOT NULL DEFAULT false,
    ADD COLUMN error text;

-- The calendar a message's events went to on their own.
ALTER TABLE messages ADD COLUMN auto_calendar text;

-- New messages that may hold an event, until they are dealt with.
CREATE TABLE calendar_queue (
    message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tries      integer NOT NULL DEFAULT 0,
    next_at    timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX calendar_queue_due ON calendar_queue (next_at);

ALTER TABLE calendar_queue ENABLE ROW LEVEL SECURITY;
ALTER TABLE calendar_queue FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON calendar_queue
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
