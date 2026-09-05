CREATE TABLE ai_general_settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  context_compression_max_tokens INTEGER NOT NULL DEFAULT 8000
    CHECK (context_compression_max_tokens BETWEEN 256 AND 32768),
  updated_at TEXT NOT NULL
);

INSERT INTO ai_general_settings(id, context_compression_max_tokens, updated_at)
VALUES (1, 8000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE ai_chat_context_summaries (
  conversation_id TEXT PRIMARY KEY
    REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  summary TEXT NOT NULL
    CHECK (length(CAST(summary AS BLOB)) BETWEEN 1 AND 262144),
  through_sequence INTEGER NOT NULL CHECK (through_sequence >= 0),
  source_message_count INTEGER NOT NULL
    CHECK (source_message_count BETWEEN 1 AND 2000),
  model_config_id TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

ALTER TABLE ai_chat_messages
  ADD COLUMN is_context_compression INTEGER NOT NULL DEFAULT 0
    CHECK (is_context_compression IN (0, 1));
