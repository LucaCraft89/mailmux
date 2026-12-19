-- The mailboxes each provider copy is in, as the provider last reported.
-- A message's memberships in an account are the union over its copies, so
-- two copies with one Message-ID (Outlook keeps a Sent Items and an Inbox
-- item for mail to yourself) no longer overwrite each other's folder.
-- NULL for copies synced before this column existed.
ALTER TABLE message_copies ADD COLUMN mailboxes text[];
