-- When notifications wait, and what is waiting.
CREATE TABLE quiet_hours (
    user_id     uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    is_on       boolean NOT NULL,
    -- Minutes after midnight where the user is; past midnight if the end is
    -- the smaller one.
    starts      integer NOT NULL,
    ends        integer NOT NULL,
    -- All of Saturday and Sunday too.
    weekends    boolean NOT NULL,
    -- Minutes ahead of UTC, as the app last said.
    utc_offset  integer NOT NULL,
    held_since  timestamptz,
    held_mail   bigint NOT NULL DEFAULT 0,
    held_answers bigint NOT NULL DEFAULT 0,
    held_reauth uuid[] NOT NULL DEFAULT '{}'
);

ALTER TABLE quiet_hours ENABLE ROW LEVEL SECURITY;
ALTER TABLE quiet_hours FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON quiet_hours
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
