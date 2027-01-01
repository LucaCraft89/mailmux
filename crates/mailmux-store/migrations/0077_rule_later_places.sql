-- The folders and labels a message had when a rule set it aside for later:
-- with one more, the user has filed it, and it stays.
ALTER TABLE rule_later ADD COLUMN places uuid[] NOT NULL DEFAULT '{}';
