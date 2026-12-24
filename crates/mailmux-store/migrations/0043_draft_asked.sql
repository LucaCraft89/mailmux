-- True while an assistant asks to send the draft; what it says and who asks
-- is in the encrypted content. Nullable, so that older backups restore.
ALTER TABLE drafts ADD COLUMN asked BOOLEAN;
