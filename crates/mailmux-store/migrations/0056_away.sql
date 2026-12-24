-- The reply sent on its own while the user is away.
CREATE TABLE away (
    user_id    uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    enabled    boolean NOT NULL,
    starts     timestamptz NOT NULL,
    ends       timestamptz NOT NULL,
    subject    text NOT NULL,
    text       text NOT NULL,
    -- Accounts whose mail is answered.
    accounts   uuid[] NOT NULL,
    -- Only people the user has written to.
    known_only boolean NOT NULL
);

-- Who got it already: once each until it is turned on anew.
CREATE TABLE away_replies (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    email      text NOT NULL,
    at         timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, email)
);

-- New messages that may get it, until they are dealt with.
CREATE TABLE away_queue (
    message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    next_at    timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX away_queue_due ON away_queue (next_at);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['away', 'away_replies', 'away_queue'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
