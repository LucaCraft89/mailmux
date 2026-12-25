-- Addresses the provider said the account may send from, which were added to
-- `aliases` on their own: one the user takes out is not added again.
-- `alias_names`: what stands before an address in From, by address.
ALTER TABLE accounts
    ADD COLUMN aliases_offered TEXT[] NOT NULL DEFAULT '{}',
    ADD COLUMN alias_names JSONB NOT NULL DEFAULT '{}';

-- The one-time code a message brings, to copy from the list.
ALTER TABLE messages ADD COLUMN code TEXT;
