-- Conversations split or merged by hand. Nothing used the table so far. The
-- messages are named by their Message-ID, not by row, so that a decision
-- outlives a message that is deleted, fetched again or restored.
DROP TABLE thread_overrides;
CREATE TABLE thread_overrides (
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind IN ('together', 'apart')),
    message_a   text NOT NULL,
    message_b   text NOT NULL,
    -- Later ones win over earlier ones where they disagree.
    position    integer NOT NULL,
    PRIMARY KEY (user_id, message_a, message_b)
);

ALTER TABLE thread_overrides ENABLE ROW LEVEL SECURITY;
ALTER TABLE thread_overrides FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON thread_overrides
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
