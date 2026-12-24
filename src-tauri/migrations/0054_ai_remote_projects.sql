ALTER TABLE ai_chat_groups ADD COLUMN remote_project TEXT
    CHECK (remote_project IS NULL OR (project_directory IS NULL AND json_valid(remote_project)));
