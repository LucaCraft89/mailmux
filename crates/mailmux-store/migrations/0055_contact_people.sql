-- Several addresses of one person: the others name the main one, and only
-- that is listed. A main contact that is gone or hidden counts for nothing:
-- its others then stand on their own again.
ALTER TABLE contacts ADD COLUMN main text;
