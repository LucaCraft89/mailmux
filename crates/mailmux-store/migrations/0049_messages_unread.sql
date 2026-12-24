-- Unread counts are asked for after every change; without this they read the
-- whole inbox. Marking a message read costs a little more (about 0.2 ms).
CREATE INDEX messages_unread ON messages (user_id) WHERE NOT is_seen;
