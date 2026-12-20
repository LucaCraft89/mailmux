-- Inbox category from the message's headers ('primary', 'updates',
-- 'promotions', 'social', 'forums'; see mailmux_mime::classify). NULL until
-- classified: mail stored before this migration is filled in by a
-- background job.
ALTER TABLE messages ADD COLUMN category text;
CREATE INDEX messages_unclassified ON messages(created_at) WHERE category IS NULL;

-- The category a message shows under: Gmail's own tab (its CATEGORY_*
-- labels, kept as keywords) wins, then the header-based one.
CREATE FUNCTION mm_category(keywords text[], category text) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        WHEN 'CATEGORY_SOCIAL' = ANY(keywords) THEN 'social'
        WHEN 'CATEGORY_PROMOTIONS' = ANY(keywords) THEN 'promotions'
        WHEN 'CATEGORY_UPDATES' = ANY(keywords) THEN 'updates'
        WHEN 'CATEGORY_FORUMS' = ANY(keywords) THEN 'forums'
        WHEN 'CATEGORY_PERSONAL' = ANY(keywords) THEN 'primary'
        ELSE coalesce(category, 'primary')
    END
$$;
