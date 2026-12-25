-- The sign-in a device registered with: signing the device out also stops its
-- notifications. NULL: registered before this, until the app next starts.
ALTER TABLE push_subscriptions ADD COLUMN session_id uuid;
