-- What the user answered to the invitation in a message: accepted,
-- tentative or declined.
ALTER TABLE messages ADD COLUMN invite_answer text
    CHECK (invite_answer IN ('accepted', 'tentative', 'declined'));
