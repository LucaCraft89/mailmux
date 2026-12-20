-- Trust badge of a message when it arrived ('suspicious', 'caution',
-- 'normal', 'trusted'; see mailmux_mime::assess_trust). NULL until worked
-- out: mail stored before this migration is filled in by a background job.
-- Opening a message works it out again with what is known then.
ALTER TABLE messages ADD COLUMN trust text;
CREATE INDEX messages_untrusted_todo ON messages(created_at) WHERE trust IS NULL;

-- Orders levels from worst (0) to best (3); unknown counts as normal.
CREATE FUNCTION mm_trust_rank(trust text) RETURNS int
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE trust WHEN 'suspicious' THEN 0 WHEN 'caution' THEN 1 WHEN 'trusted' THEN 3 ELSE 2 END
$$;
