-- Text inside attachments is added to search_tsv by a background job.
-- `files_indexed` marks the messages it has been through.
ALTER TABLE messages ADD COLUMN files_indexed boolean NOT NULL DEFAULT false;
CREATE INDEX messages_files_todo ON messages (created_at DESC)
    WHERE NOT files_indexed AND (has_attachments OR attachment_names <> '{}');
