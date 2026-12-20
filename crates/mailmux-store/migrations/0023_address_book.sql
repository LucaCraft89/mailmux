-- The address book proper: contacts the user added, edited or imported
-- (`saved`), next to the ones picked up from mail. A name the user set
-- (`name_locked`) is not overwritten by display names in new mail.
ALTER TABLE contacts ADD COLUMN saved boolean NOT NULL DEFAULT false;
ALTER TABLE contacts ADD COLUMN name_locked boolean NOT NULL DEFAULT false;
