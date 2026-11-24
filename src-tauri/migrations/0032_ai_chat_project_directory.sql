-- Existing groups keep their conversations and can attach a directory on demand.
ALTER TABLE ai_chat_groups ADD COLUMN project_directory TEXT;
CREATE UNIQUE INDEX ai_chat_project_directory ON ai_chat_groups(project_directory)
    WHERE project_directory IS NOT NULL;
