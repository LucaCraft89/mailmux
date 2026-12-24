-- Further addresses that reach an account's mailbox, lower case. NULL: none.
ALTER TABLE accounts ADD COLUMN aliases text[];

-- Every address that is the user's own, lower case. Rows are the user's
-- only, as in `accounts`.
CREATE VIEW own_addresses WITH (security_invoker = true) AS
    SELECT a.id AS account_id, lower(e.email) AS email
    FROM accounts a, unnest(array_prepend(a.email, a.aliases)) AS e(email);
