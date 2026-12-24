-- AI assistants the user connected (MCP, `/mcp`): each has its own key and
-- may read the mail of some or all accounts. Removing the row ends it.
CREATE TABLE agents (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        text NOT NULL,
    -- SHA-256 of the key; the key itself is shown once and not stored.
    token_hash  bytea NOT NULL UNIQUE,
    -- Null: every account, also ones added later.
    account_ids uuid[],
    created_at  timestamptz NOT NULL DEFAULT now(),
    last_used   timestamptz
);
CREATE INDEX agents_user ON agents(user_id);

ALTER TABLE agents ENABLE ROW LEVEL SECURITY;
ALTER TABLE agents FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON agents
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
