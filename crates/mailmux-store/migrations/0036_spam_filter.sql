-- A spam filter that learns from the user's own mail, per account and off
-- until switched on.
ALTER TABLE accounts ADD COLUMN spam_filter boolean NOT NULL DEFAULT false;

-- The filter moved it to Spam. It does not learn from its own verdicts;
-- the user taking such a message out again it does learn from.
ALTER TABLE messages ADD COLUMN spam_filtered boolean NOT NULL DEFAULT false;

-- What it learned, worked out from the mail itself (not backed up): in how
-- many spam and other messages of the sample each word was.
CREATE TABLE spam_models (
    user_id  uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    spam     int NOT NULL,
    ham      int NOT NULL,
    -- Verdicts of the user it was built from; built again when that changes.
    verdicts bigint NOT NULL,
    built_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE spam_words (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    word    text NOT NULL,
    spam    int NOT NULL,
    ham     int NOT NULL,
    PRIMARY KEY (user_id, word)
);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['spam_models', 'spam_words'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
