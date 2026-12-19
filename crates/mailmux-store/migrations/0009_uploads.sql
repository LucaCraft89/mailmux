-- Files uploaded from the composer: attachments and inline images. The bytes
-- live in the encrypted blob store under the plaintext hash, like raw
-- messages; drafts, the outbox and sends refer to them by id.
CREATE TABLE uploads (
    id           uuid PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blob_hash    text NOT NULL,
    filename     text NOT NULL,
    content_type text NOT NULL,
    size         bigint NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX uploads_user ON uploads (user_id, created_at);

ALTER TABLE uploads ENABLE ROW LEVEL SECURITY;
ALTER TABLE uploads FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON uploads
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
