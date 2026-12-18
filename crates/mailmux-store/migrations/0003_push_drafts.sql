-- Push subscriptions: Web Push (browsers) and UnifiedPush (Android) endpoints.
-- Both speak RFC 8030 with RFC 8291 encryption, so they share one table.
-- Payloads are content-free wake-ups (event type and counts only). The
-- keys are the subscriber's public encryption key and auth secret: not
-- secrets of ours, but they are only usable together with the endpoint.
CREATE TABLE push_subscriptions (
    id              uuid PRIMARY KEY,
    user_id         uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind            text NOT NULL CHECK (kind IN ('webpush', 'unifiedpush')),
    endpoint        text NOT NULL,
    p256dh          text NOT NULL,
    auth            text NOT NULL,
    device_name     text NOT NULL DEFAULT '',
    created_at      timestamptz NOT NULL DEFAULT now(),
    last_success_at timestamptz,
    failures        integer NOT NULL DEFAULT 0,
    UNIQUE (user_id, endpoint)
);

-- Drafts kept by Mailmux and synced across the user's clients. The content
-- (recipients, subject, body) is encrypted with the user's data key.
CREATE TABLE drafts (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id  uuid REFERENCES accounts(id) ON DELETE SET NULL,
    content_enc bytea NOT NULL,
    -- Bumped on every save; clients send the revision they edited so a stale
    -- save from another device is rejected instead of silently overwriting.
    revision    bigint NOT NULL DEFAULT 1,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX drafts_user_updated ON drafts (user_id, updated_at DESC);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['push_subscriptions', 'drafts']
    LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
