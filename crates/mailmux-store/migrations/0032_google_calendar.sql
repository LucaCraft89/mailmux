-- A calendar target can be Google's: then `password_enc` holds the refresh
-- token of the user's consent, and `username` the Google address.
ALTER TABLE calendar_targets
    ADD COLUMN kind text NOT NULL DEFAULT 'caldav' CHECK (kind IN ('caldav', 'google'));
