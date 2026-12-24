-- Pictures and fonts of the users' own themes, encrypted. A theme names
-- one by its hash; the newest few of each kind are kept, as devices can
-- have different themes.
CREATE TABLE theme_files (
    user_id    uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       text NOT NULL CHECK (kind IN ('background', 'font')),
    hash       text NOT NULL,
    data_enc   bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, kind, hash)
);

ALTER TABLE theme_files ENABLE ROW LEVEL SECURITY;
ALTER TABLE theme_files FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON theme_files
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
