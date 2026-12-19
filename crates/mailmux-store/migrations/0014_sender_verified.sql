-- True when the receiving server reported a DMARC pass for the From domain
-- (see mailmux_mime::ParsedMessage::dmarc_pass). Brand logos and site icons
-- are shown only for such senders. Older messages stay false.
ALTER TABLE messages ADD COLUMN sender_verified boolean NOT NULL DEFAULT false;
