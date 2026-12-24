-- Mail the user keeps from language models and assistants outside this
-- server. A conversation is kept whole when one of its messages is in one of
-- these accounts, has one of these labels, or is from or to one of these
-- people (patterns as in sender_lists).
CREATE TABLE ai_private (
    user_id     uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    account_ids uuid[] NOT NULL DEFAULT '{}',
    label_ids   uuid[] NOT NULL DEFAULT '{}',
    people      text[] NOT NULL DEFAULT '{}'
);

ALTER TABLE ai_private ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_private FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON ai_private
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
