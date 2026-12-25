-- Who read a message the user sent, as their receipt says.
CREATE TABLE read_receipts (
    user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- Not messages.id: the sent copy may only arrive with a later sync.
    message_id_hdr text NOT NULL,
    reader         text NOT NULL,
    read_at        timestamptz NOT NULL,
    PRIMARY KEY (user_id, message_id_hdr, reader)
);

-- Messages that asked the user for a receipt, and what became of it.
CREATE TABLE receipt_answers (
    user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id_hdr text NOT NULL,
    sent           boolean NOT NULL,
    PRIMARY KEY (user_id, message_id_hdr)
);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['read_receipts', 'receipt_answers'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format($p$CREATE POLICY user_isolation ON %I
            USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')
            WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
                   OR current_setting('mailmux.system', true) = 'on')$p$, t);
    END LOOP;
END $$;
