-- Which version of which event a message invites to or calls off, so that an
-- older invitation can say that a later mail replaced it.
CREATE TABLE event_mails (
    message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    uid_hash   bytea NOT NULL,
    -- The one date of a series it is about; empty for all of it.
    occurrence text NOT NULL,
    sequence   bigint NOT NULL,
    stamp      timestamptz,
    cancels    boolean NOT NULL
);
CREATE INDEX event_mails_uid ON event_mails (user_id, uid_hash);

ALTER TABLE event_mails ENABLE ROW LEVEL SECURITY;
ALTER TABLE event_mails FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON event_mails
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
