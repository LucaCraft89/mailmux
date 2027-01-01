-- Accounts whose mail does not notify (address ''), or single addresses of them.
CREATE TABLE quiet_accounts (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    address    text NOT NULL DEFAULT '',
    PRIMARY KEY (user_id, account_id, address)
);
CREATE INDEX quiet_accounts_account ON quiet_accounts (account_id);

-- Mail that a rule archives or deletes some days later. What and when is in
-- the actions of the rule.
CREATE TABLE rule_later (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    rule_id    uuid NOT NULL REFERENCES rules(id) ON DELETE CASCADE,
    message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    from_at    timestamptz NOT NULL,
    PRIMARY KEY (rule_id, message_id)
);
CREATE INDEX rule_later_message ON rule_later (message_id);
CREATE INDEX rule_later_user ON rule_later (user_id);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['quiet_accounts', 'rule_later'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
