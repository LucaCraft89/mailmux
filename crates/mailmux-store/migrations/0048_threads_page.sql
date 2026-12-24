-- The order conversations are listed in, so that a page is read from the
-- index instead of sorting the whole mailbox. Replaces threads_user_last,
-- which put missing dates first and could not serve that order.
CREATE INDEX threads_page ON threads(user_id, last_date DESC NULLS LAST, id DESC);
DROP INDEX threads_user_last;
