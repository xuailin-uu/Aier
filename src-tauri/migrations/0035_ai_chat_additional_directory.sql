-- A conversation may use a user-picked directory independently of its collection.
ALTER TABLE ai_chat_conversations ADD COLUMN additional_directory TEXT;
ALTER TABLE ai_chat_conversations ADD COLUMN additional_directory_identity TEXT
    CHECK ((additional_directory IS NULL) = (additional_directory_identity IS NULL));
