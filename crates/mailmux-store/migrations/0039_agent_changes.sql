-- Whether an assistant may also organise mail and write drafts. Sending and
-- deleting stay with the user.
ALTER TABLE agents ADD COLUMN can_change boolean NOT NULL DEFAULT false;
