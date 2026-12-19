-- Two-factor hardening: replay protection for TOTP codes and one-time
-- recovery codes (SHA-256 of the user id and the normalised code).
ALTER TABLE users ADD COLUMN totp_last_step bigint;
ALTER TABLE users ADD COLUMN recovery_codes bytea[] NOT NULL DEFAULT '{}';
