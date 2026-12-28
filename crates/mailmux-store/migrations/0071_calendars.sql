-- Several calendar accounts. The first by (main DESC, created_at) is the one
-- used when nothing says otherwise.
ALTER TABLE calendar_targets
    DROP CONSTRAINT calendar_targets_pkey,
    ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid() PRIMARY KEY,
    ADD COLUMN main boolean NOT NULL DEFAULT false,
    -- Mail accounts whose events go here.
    ADD COLUMN accounts uuid[] NOT NULL DEFAULT '{}';
CREATE INDEX calendar_targets_user ON calendar_targets (user_id);

-- Where an event went, so that its changes go there too.
CREATE TABLE calendar_places (
    user_id   uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    uid_hash  bytea NOT NULL,
    target_id uuid NOT NULL REFERENCES calendar_targets(id) ON DELETE CASCADE,
    calendar  text NOT NULL,
    PRIMARY KEY (user_id, uid_hash)
);
CREATE INDEX calendar_places_target ON calendar_places (target_id);
ALTER TABLE calendar_places ENABLE ROW LEVEL SECURITY;
ALTER TABLE calendar_places FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON calendar_places
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
