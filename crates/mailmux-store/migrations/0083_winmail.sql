-- The files in a winmail.dat can be read now: go through the messages with one
-- again. Until then their files are not listed, as the parts have new numbers.
SET LOCAL mailmux.system = 'on';
UPDATE messages SET files = NULL, files_indexed = false, scans_indexed = false
WHERE has_attachments AND lower(array_to_string(attachment_names, '/')) LIKE '%winmail.dat%';
