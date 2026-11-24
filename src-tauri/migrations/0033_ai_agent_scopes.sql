-- A missing identity keeps the marker-based ownership of earlier managed projects.
ALTER TABLE ai_chat_groups ADD COLUMN directory_identity TEXT;
CREATE UNIQUE INDEX ai_agent_scope_identity ON ai_chat_groups(directory_identity)
    WHERE directory_identity IS NOT NULL;
ALTER TABLE ai_chat_groups ADD COLUMN last_agent_conversation_id TEXT
    REFERENCES ai_chat_conversations(id) ON DELETE SET NULL;
