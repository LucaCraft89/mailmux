-- A calendar target can be Microsoft's: then `password_enc` holds the refresh
-- token of the user's consent, and `username` the Outlook address.
ALTER TABLE calendar_targets
    DROP CONSTRAINT calendar_targets_kind_check,
    ADD CONSTRAINT calendar_targets_kind_check CHECK (kind IN ('caldav', 'google', 'microsoft'));
