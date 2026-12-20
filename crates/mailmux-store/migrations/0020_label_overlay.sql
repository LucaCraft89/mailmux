-- Mailmux's own labels, for any account. Membership is keyed by the
-- message's Message-ID (or, lacking one, its content hash) instead of the
-- stored row's id, so labels survive a re-sync, a UIDVALIDITY change, a
-- move between folders and a restore from backup.

DROP TABLE message_labels;

ALTER TABLE labels ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();
ALTER TABLE labels DROP CONSTRAINT labels_user_id_name_key;
CREATE UNIQUE INDEX labels_user_name ON labels (user_id, lower(name));

CREATE FUNCTION mm_msg_key(message_id_hdr text, blob_hash text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$ SELECT coalesce(message_id_hdr, 'blob:' || blob_hash) $$;

CREATE TABLE label_members (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label_id   uuid NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
    msg_key    text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (label_id, msg_key)
);
CREATE INDEX label_members_key ON label_members (user_id, msg_key);
CREATE INDEX messages_msg_key ON messages (user_id, mm_msg_key(message_id_hdr, blob_hash));

ALTER TABLE label_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE label_members FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON label_members
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
