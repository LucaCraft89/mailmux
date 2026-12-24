-- When a message was put in a mailbox: Mailmux empties the Trash it keeps for
-- POP3 accounts itself. What is there now counts from the upgrade.
ALTER TABLE message_mailboxes ADD COLUMN added_at timestamptz NOT NULL DEFAULT now();
