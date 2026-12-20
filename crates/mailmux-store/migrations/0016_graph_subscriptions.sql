-- Microsoft Graph change-notification subscriptions, one per Outlook
-- account. Graph echoes the client state in every notification; only its
-- SHA-256 is kept, to check that a notification is genuine.
CREATE TABLE graph_subscriptions (
    account_id        uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    user_id           uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    subscription_id   text NOT NULL UNIQUE,
    client_state_hash bytea NOT NULL,
    -- The notification URL the subscription was made for: a new public URL
    -- means a new subscription.
    notification_url  text NOT NULL,
    expires_at        timestamptz NOT NULL,
    updated_at        timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE graph_subscriptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE graph_subscriptions FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON graph_subscriptions
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
