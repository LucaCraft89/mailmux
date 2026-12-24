-- Text recognised in scanned attachments goes into search_tsv too, when the
-- server can do that. `scans_indexed` marks the messages it has been
-- through; which attachments are scans only shows when they are read.
ALTER TABLE messages ADD COLUMN scans_indexed boolean NOT NULL DEFAULT false;
CREATE INDEX messages_scans_todo ON messages (created_at DESC)
    WHERE NOT scans_indexed AND files_indexed AND attachment_names <> '{}';
