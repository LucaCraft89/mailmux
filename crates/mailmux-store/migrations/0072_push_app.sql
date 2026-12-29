-- A phone whose app gets its notifications straight from this server, over a
-- connection of its own. What it has not said it got waits here.
ALTER TABLE push_subscriptions
    DROP CONSTRAINT push_subscriptions_kind_check,
    ADD CONSTRAINT push_subscriptions_kind_check CHECK (kind IN ('webpush', 'unifiedpush', 'app'));

CREATE TABLE push_waiting (
    id              bigserial PRIMARY KEY,
    user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    subscription_id uuid NOT NULL REFERENCES push_subscriptions(id) ON DELETE CASCADE,
    -- As in a push: what kind of notice, and how many.
    notice          jsonb NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX push_waiting_subscription ON push_waiting (subscription_id, id);
ALTER TABLE push_waiting ENABLE ROW LEVEL SECURITY;
ALTER TABLE push_waiting FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON push_waiting
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
