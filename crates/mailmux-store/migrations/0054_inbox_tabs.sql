-- The user's own inbox tabs, and mail put in another tab than the one its
-- headers say. A tab is named by a built-in word ('primary', ...) or by the
-- id of an own one.
CREATE TABLE inbox_tabs (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name       text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX inbox_tabs_name ON inbox_tabs (user_id, lower(name));

-- All mail of a sender.
CREATE TABLE tab_senders (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    address text NOT NULL,
    tab     text NOT NULL,
    PRIMARY KEY (user_id, address)
);

-- Single messages, by hand or by a rule. Keyed like label_members, so that
-- they outlive a re-sync and a restore. These win over tab_senders.
CREATE TABLE tab_moves (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    msg_key text NOT NULL,
    tab     text NOT NULL,
    PRIMARY KEY (user_id, msg_key)
);

-- What the two say about a message, for the lists.
ALTER TABLE messages ADD COLUMN category_set text;
CREATE INDEX messages_category_set ON messages (user_id, category_set) WHERE category_set IS NOT NULL;

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['inbox_tabs', 'tab_senders', 'tab_moves'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
