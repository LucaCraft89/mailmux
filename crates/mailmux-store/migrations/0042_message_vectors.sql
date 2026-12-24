-- Always there in the Docker setup. Elsewhere a superuser has to run this
-- once (package `postgresql-16-pgvector`); without it the upgrade stops here.
CREATE EXTENSION IF NOT EXISTS vector;

-- What each message is about, as a point in the space of a language model:
-- messages close to the point of a question are likely to answer it. Made
-- in the background and made again when the model changes; not backed up.
CREATE TABLE message_vectors (
    message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    model      text NOT NULL,
    -- Length 1. Null: nothing to read, or the model refused it.
    vec        vector
);
CREATE INDEX message_vectors_user ON message_vectors(user_id);
-- Every search reads all of a user's vectors: keep them in the table itself.
ALTER TABLE message_vectors ALTER COLUMN vec SET STORAGE PLAIN;

ALTER TABLE message_vectors ENABLE ROW LEVEL SECURITY;
ALTER TABLE message_vectors FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON message_vectors
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
