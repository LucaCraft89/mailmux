-- A user's overview of new mail, written by the language model: the last one
-- (encrypted with the user's key), the one being made, and when to make one
-- every day.
CREATE TABLE digests (
    user_id    uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    -- Every day at this time; null: only when asked.
    next_at    timestamptz,
    lang       text NOT NULL DEFAULT '',
    -- The model's host the user agreed to send mail to.
    host       text NOT NULL DEFAULT '',
    -- One is being made, or is tried again then. Null: none.
    due_at     timestamptz,
    due_days   integer NOT NULL DEFAULT 1,
    -- The one being made is the daily one.
    due_daily  boolean NOT NULL DEFAULT false,
    tries      integer NOT NULL DEFAULT 0,
    -- Why the last one failed.
    error      text,
    made_at    timestamptz,
    seen       boolean NOT NULL DEFAULT true,
    body_enc   bytea
);
CREATE INDEX digests_next ON digests (next_at) WHERE next_at IS NOT NULL;
CREATE INDEX digests_due ON digests (due_at) WHERE due_at IS NOT NULL;

ALTER TABLE digests ENABLE ROW LEVEL SECURITY;
ALTER TABLE digests FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON digests
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
