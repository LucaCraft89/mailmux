-- A rule for one address of its account.
ALTER TABLE rules ADD COLUMN address text;

-- Inbox tabs whose mail does not notify: a built-in word or the id of an
-- own one, as in 0054.
CREATE TABLE quiet_tabs (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tab     text NOT NULL,
    PRIMARY KEY (user_id, tab)
);

ALTER TABLE quiet_tabs ENABLE ROW LEVEL SECURITY;
ALTER TABLE quiet_tabs FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON quiet_tabs
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
