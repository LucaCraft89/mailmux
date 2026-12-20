-- Snooze: `threads.snoozed_until` (0001) hides a thread from the inbox until
-- then. When it wakes, `woke_at` keeps it at the top of the list: the
-- thread's date stays at least the wake time.
ALTER TABLE threads ADD COLUMN woke_at timestamptz;
CREATE INDEX threads_snoozed ON threads(snoozed_until) WHERE snoozed_until IS NOT NULL;
