-- Address books read from CardDAV servers (one way: server to Mailmux).
-- `password_enc` is encrypted with the user's data key. `fingerprint` sums
-- up the address books' change tags at the last sync, so an unchanged
-- server is not read again. `error` is a short code, null when all is well.
CREATE TABLE carddav_sources (
    id           uuid PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    url          text NOT NULL,
    username     text NOT NULL,
    password_enc bytea NOT NULL,
    fingerprint  text,
    error        text,
    synced_at    timestamptz,
    checked_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, url, username)
);

-- What each source held at the last sync, to tell what the server changed
-- from what the user changed here. `owned`: the contact was saved because
-- of the source, so it goes when the source drops it.
CREATE TABLE carddav_entries (
    source_id uuid NOT NULL REFERENCES carddav_sources(id) ON DELETE CASCADE,
    user_id   uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    email     text NOT NULL,
    name      text NOT NULL,
    owned     boolean NOT NULL,
    PRIMARY KEY (source_id, email)
);
CREATE INDEX carddav_entries_email ON carddav_entries (user_id, email);

ALTER TABLE carddav_sources ENABLE ROW LEVEL SECURITY;
ALTER TABLE carddav_sources FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON carddav_sources
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
ALTER TABLE carddav_entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE carddav_entries FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON carddav_entries
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
