-- Which messages a client has already handed in, by the id the client gave
-- them: one that got no answer asks again, and the message goes out once.
CREATE TABLE send_keys (
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    client_id   uuid NOT NULL,
    outbox_id   uuid NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, client_id)
);

ALTER TABLE send_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE send_keys FORCE ROW LEVEL SECURITY;
CREATE POLICY user_isolation ON send_keys
    USING (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on')
    WITH CHECK (user_id = nullif(current_setting('mailmux.user_id', true), '')::uuid
           OR current_setting('mailmux.system', true) = 'on');
