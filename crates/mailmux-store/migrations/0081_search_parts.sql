-- The search index gets the parts of words that Postgres keeps whole, such as
-- report_final_v2.pdf. Mail from before this is caught up in the background.
ALTER TABLE messages ADD COLUMN parts_indexed boolean NOT NULL DEFAULT false;
CREATE INDEX messages_parts_todo ON messages (id) WHERE NOT parts_indexed;
