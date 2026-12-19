-- People the user writes to or hears from, for recipient suggestions.
-- Built from message headers as mail is imported: recipients of the user's
-- own messages count as "sent", senders of everything else as "received".
CREATE TABLE contacts (
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    email       text NOT NULL,
    name        text NOT NULL DEFAULT '',
    sent_count  integer NOT NULL DEFAULT 0,
    recv_count  integer NOT NULL DEFAULT 0,
    last_at     timestamptz,
    -- The user asked not to see this address suggested again.
    hidden      boolean NOT NULL DEFAULT false,
    PRIMARY KEY (user_id, email)
);
CREATE INDEX contacts_email_prefix ON contacts (user_id, email text_pattern_ops);

ALTER TABLE contacts ENABLE ROW LEVEL SECURITY;
ALTER TABLE contacts FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON contacts
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');

-- Backfill from mail already imported (names only for senders: recipient
-- names were not stored before).
SELECT set_config('mailmux.system', 'on', true);

INSERT INTO contacts (user_id, email, name, recv_count, last_at)
SELECT m.user_id, m.from_addr,
       coalesce((array_agg(nullif(m.from_name, '') ORDER BY m.date DESC NULLS LAST)
                 FILTER (WHERE m.from_name <> ''))[1], ''),
       count(*), max(m.date)
FROM messages m
WHERE m.from_addr LIKE '%@%'
  AND m.from_addr NOT IN (SELECT lower(a.email) FROM accounts a WHERE a.user_id = m.user_id)
GROUP BY m.user_id, m.from_addr;

INSERT INTO contacts (user_id, email, sent_count, last_at)
SELECT m.user_id, r.addr, count(*), max(m.date)
FROM messages m
CROSS JOIN LATERAL unnest(m.to_addrs || m.cc_addrs || m.bcc_addrs) AS r(addr)
WHERE m.from_addr IN (SELECT lower(a.email) FROM accounts a WHERE a.user_id = m.user_id)
  AND r.addr LIKE '%@%'
  AND r.addr NOT IN (SELECT lower(a.email) FROM accounts a WHERE a.user_id = m.user_id)
GROUP BY m.user_id, r.addr
ON CONFLICT (user_id, email) DO UPDATE
    SET sent_count = EXCLUDED.sent_count,
        last_at = greatest(contacts.last_at, EXCLUDED.last_at);
