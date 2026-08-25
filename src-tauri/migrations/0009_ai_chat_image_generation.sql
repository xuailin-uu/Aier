ALTER TABLE ai_chat_messages
  ADD COLUMN generation_kind TEXT NOT NULL DEFAULT 'chat'
    CHECK (generation_kind IN ('chat', 'imageGeneration'));

CREATE TABLE ai_chat_attachments_v2 (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  message_id TEXT REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
  storage_key TEXT NOT NULL UNIQUE,
  file_name TEXT NOT NULL,
  media_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL CHECK (byte_size >= 0 AND byte_size <= 20971520),
  kind TEXT NOT NULL CHECK (kind IN ('image', 'text')),
  state TEXT NOT NULL DEFAULT 'staged' CHECK (state IN ('staged', 'attached')),
  created_at TEXT NOT NULL
);

INSERT INTO ai_chat_attachments_v2(
  id, conversation_id, message_id, storage_key, file_name, media_type,
  byte_size, kind, state, created_at
)
SELECT
  id, conversation_id, message_id, storage_key, file_name, media_type,
  byte_size, kind, state, created_at
FROM ai_chat_attachments;

DROP TABLE ai_chat_attachments;
ALTER TABLE ai_chat_attachments_v2 RENAME TO ai_chat_attachments;

CREATE INDEX idx_ai_chat_attachments_conversation
  ON ai_chat_attachments(conversation_id, message_id);
CREATE INDEX idx_ai_chat_attachments_staged
  ON ai_chat_attachments(state, created_at);
