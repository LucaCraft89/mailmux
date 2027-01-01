-- Certified mail was taken for a forgery: its badge is worked out again.
SET LOCAL mailmux.system = 'on';
UPDATE messages SET trust = NULL WHERE trust = 'suspicious' AND from_addr ILIKE 'posta-certificata@%';
