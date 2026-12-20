-- Senders the user blocked (their mail goes to Spam) or allowed (their
-- mail is taken out of Spam). `pattern` is a lowercase address
-- ("a@shop.example") or a domain with a leading @ ("@shop.example", which
-- covers its subdomains too).
CREATE TABLE sender_lists (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    pattern    text NOT NULL,
    kind       text NOT NULL CHECK (kind IN ('block', 'allow')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, pattern)
);

-- Does `addr` fall under `pattern`?
CREATE FUNCTION mm_sender_match(pattern text, addr text) RETURNS boolean
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        WHEN left(pattern, 1) = '@' THEN
            split_part(lower(addr), '@', 2) = substr(pattern, 2)
            OR split_part(lower(addr), '@', 2) LIKE '%.' || substr(pattern, 2)
        ELSE lower(addr) = pattern
    END
$$;

ALTER TABLE sender_lists ENABLE ROW LEVEL SECURITY;
ALTER TABLE sender_lists FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON sender_lists
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
