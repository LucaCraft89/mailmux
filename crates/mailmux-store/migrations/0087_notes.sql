-- What the user wrote to themselves about a conversation. Kept by the keys of
-- its messages (as labels are, see 0020), so it survives a re-sync, a restore
-- and the joining or splitting of conversations.
CREATE TABLE thread_notes (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    msg_keys   text[] NOT NULL,
    body       text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX thread_notes_user ON thread_notes (user_id);

ALTER TABLE thread_notes ENABLE ROW LEVEL SECURITY;
ALTER TABLE thread_notes FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON thread_notes
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
