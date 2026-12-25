-- Changes made here go back to the address book server too, when the user
-- asks for it (null: no).
ALTER TABLE carddav_sources ADD COLUMN write_back boolean;
