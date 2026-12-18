-- Mark-and-sweep for full re-lists (e.g. Gmail history expired): a re-list
-- clears the mark on every copy of the account, each copy the provider
-- reports sets it again, and copies still unmarked at the end are removed.
ALTER TABLE message_copies ADD COLUMN seen_in_rescan boolean NOT NULL DEFAULT true;
