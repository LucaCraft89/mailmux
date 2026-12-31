-- Single addresses next to whole accounts, as in `account_groups`:
-- [{"account_id": uuid, "address": lower case}].
ALTER TABLE away ADD COLUMN addresses jsonb NOT NULL DEFAULT '[]';
ALTER TABLE calendar_targets ADD COLUMN addresses jsonb NOT NULL DEFAULT '[]';
-- With addresses, `account_ids` is never null, which would be all accounts.
ALTER TABLE agents ADD COLUMN addresses jsonb NOT NULL DEFAULT '[]',
    ADD CONSTRAINT agents_addresses_limit CHECK (account_ids IS NOT NULL OR addresses = '[]');
