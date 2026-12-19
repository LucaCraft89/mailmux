-- Which uploads a draft or queued message still uses, in plain text (draft
-- and outbox content is encrypted). Uploads that nothing refers to are
-- deleted after a grace period.
ALTER TABLE drafts ADD COLUMN upload_ids uuid[] NOT NULL DEFAULT '{}';
ALTER TABLE outbox ADD COLUMN upload_ids uuid[] NOT NULL DEFAULT '{}';
CREATE INDEX uploads_created ON uploads (created_at);
