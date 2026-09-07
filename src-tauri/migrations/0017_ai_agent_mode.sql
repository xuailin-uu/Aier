-- Mode is immutable for a conversation, so history and summaries cannot cross modes.
ALTER TABLE ai_chat_conversations ADD COLUMN agent_mode INTEGER NOT NULL DEFAULT 0
  CHECK (agent_mode IN (0, 1));
ALTER TABLE ai_chat_messages ADD COLUMN tool_calls_json TEXT NOT NULL DEFAULT '[]'
  CHECK (json_valid(tool_calls_json));
