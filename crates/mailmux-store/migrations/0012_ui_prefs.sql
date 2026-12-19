-- Per-user UI preferences shared by all of the user's clients (theme, sending
-- defaults, layout, customization). The document's shape belongs to the app;
-- the server merges patches into it and bumps the revision.
CREATE TABLE ui_prefs (
    user_id    uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    revision   bigint NOT NULL DEFAULT 0,
    doc        jsonb NOT NULL DEFAULT '{}',
    updated_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE ui_prefs ENABLE ROW LEVEL SECURITY;
ALTER TABLE ui_prefs FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON ui_prefs
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
