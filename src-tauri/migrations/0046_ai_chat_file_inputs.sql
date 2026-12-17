-- SQLite CHECK constraints cannot be altered in place. Preserve all existing rows and indexes.
CREATE TABLE ai_chat_attachments_v4 (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  message_id TEXT REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
  storage_key TEXT NOT NULL UNIQUE,
  file_name TEXT NOT NULL,
  media_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL CHECK (byte_size >= 0 AND
    ((kind = 'image' AND byte_size <= 402653184) OR byte_size < 52428800)),
  kind TEXT NOT NULL CHECK (kind IN ('image', 'text', 'file')),
  state TEXT NOT NULL DEFAULT 'staged' CHECK (state IN ('staged', 'attached')),
  created_at TEXT NOT NULL,
  generation_quality TEXT CHECK (generation_quality IS NULL OR generation_quality IN ('auto','low','medium','high'))
);
INSERT INTO ai_chat_attachments_v4
  SELECT id,conversation_id,message_id,storage_key,file_name,media_type,byte_size,kind,state,created_at,generation_quality
  FROM ai_chat_attachments;
DROP TABLE ai_chat_attachments;
ALTER TABLE ai_chat_attachments_v4 RENAME TO ai_chat_attachments;
CREATE INDEX idx_ai_chat_attachments_conversation ON ai_chat_attachments(conversation_id, message_id);
CREATE INDEX idx_ai_chat_attachments_staged ON ai_chat_attachments(state, created_at);
CREATE INDEX idx_ai_chat_generated_images ON ai_chat_attachments(state, kind, created_at DESC, id DESC, media_type, generation_quality);
