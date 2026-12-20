-- Mail rules: a search query (the same language as the search bar) and the
-- actions to take on new incoming mail that matches it.
CREATE TABLE rules (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        text NOT NULL,
    enabled     boolean NOT NULL DEFAULT true,
    query       text NOT NULL,
    -- Only this account's mail; null means every account.
    account_id  uuid REFERENCES accounts(id) ON DELETE CASCADE,
    actions     jsonb NOT NULL DEFAULT '[]',
    -- Rules run in this order.
    position    integer NOT NULL DEFAULT 0,
    hits        bigint NOT NULL DEFAULT 0,
    last_hit_at timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX rules_user ON rules (user_id, position);

ALTER TABLE rules ENABLE ROW LEVEL SECURITY;
ALTER TABLE rules FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON rules
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
