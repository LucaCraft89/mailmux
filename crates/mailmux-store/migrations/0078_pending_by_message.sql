-- A sync asks for every message it reports whether a change to it still waits.
CREATE INDEX pending_actions_message ON pending_actions (account_id, (action->>'remote_id'));
