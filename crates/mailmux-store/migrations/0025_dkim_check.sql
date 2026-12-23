-- Signing domain of a DKIM signature Mailmux verified itself when the
-- message arrived (aligned with From); NULL when none was.
ALTER TABLE messages ADD COLUMN dkim_domain text;

-- IMAP and POP3 servers often add no Authentication-Results header of their
-- own, so the topmost one may have been written by the sender. Badges and
-- brand logos of that mail were worked out believing it: work them out
-- again (the trust job fills in rows whose trust is NULL).
UPDATE messages m SET trust = NULL, sender_verified = false
FROM accounts a
WHERE a.id = m.account_id AND a.provider IN ('imap', 'pop3');
