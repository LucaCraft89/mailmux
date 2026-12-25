-- What is attached to a message, for the list of all files:
-- [{"part", "name", "type", "size", "kind"}]. Null until it is known: new mail
-- has it on arrival, a background job fills in the rest.
ALTER TABLE messages ADD COLUMN files jsonb;
CREATE INDEX messages_files_unknown ON messages (created_at DESC)
    WHERE files IS NULL AND has_attachments;
CREATE INDEX messages_with_files ON messages (user_id, date DESC, id DESC)
    WHERE has_attachments;
