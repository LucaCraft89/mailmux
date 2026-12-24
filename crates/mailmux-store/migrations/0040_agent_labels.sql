-- Limits an assistant to conversations with one of these Mailmux labels.
-- Null: no limit. A deleted label stays in the list and matches nothing, so
-- deleting one never widens what an assistant sees.
ALTER TABLE agents ADD COLUMN label_ids uuid[];
