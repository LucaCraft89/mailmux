-- A failed login is kept with the address that was tried, not with a user.
CREATE INDEX audit_log_email ON audit_log ((detail->>'email'), id DESC) WHERE user_id IS NULL;
