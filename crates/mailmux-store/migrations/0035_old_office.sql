-- Old Office files can be read now: go through the messages with one again.
SET LOCAL mailmux.system = 'on';
UPDATE messages SET files_indexed = false
WHERE files_indexed AND array_to_string(attachment_names, '/') || '/' ~* '\.(doc|dot|xls|xlt|ppt|pps|pot)\s*/';
