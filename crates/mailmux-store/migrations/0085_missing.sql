-- What the mail server refuses to hand over, as its provider module says:
-- {"messages": 2, "folders": ["Old"]}. Others are in left_out.
ALTER TABLE accounts ADD COLUMN missing jsonb NOT NULL DEFAULT '{}';
