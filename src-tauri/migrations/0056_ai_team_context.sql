CREATE TABLE ai_team_context (
  run_id TEXT PRIMARY KEY REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  content TEXT NOT NULL
);
