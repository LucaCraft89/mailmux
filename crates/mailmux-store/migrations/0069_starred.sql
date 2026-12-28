-- The Starred view: few of a user's messages.
CREATE INDEX messages_starred ON messages (user_id, thread_id) WHERE is_flagged;
