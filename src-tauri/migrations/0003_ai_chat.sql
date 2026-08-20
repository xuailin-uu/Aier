CREATE TABLE ai_chat_groups (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL COLLATE NOCASE UNIQUE,
  sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE ai_chat_conversations (
  id TEXT PRIMARY KEY,
  group_id TEXT REFERENCES ai_chat_groups(id) ON DELETE SET NULL,
  title TEXT NOT NULL,
  title_source TEXT NOT NULL DEFAULT 'automatic'
    CHECK (title_source IN ('automatic', 'manual')),
  model_config_id TEXT,
  is_pinned INTEGER NOT NULL DEFAULT 0 CHECK (is_pinned IN (0, 1)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_ai_chat_conversations_group_updated
  ON ai_chat_conversations(group_id, updated_at DESC);
CREATE INDEX idx_ai_chat_conversations_pinned_updated
  ON ai_chat_conversations(is_pinned DESC, updated_at DESC);

CREATE TABLE ai_chat_messages (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  sequence INTEGER NOT NULL CHECK (sequence >= 0),
  role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
  status TEXT NOT NULL DEFAULT 'completed'
    CHECK (status IN ('streaming', 'completed', 'cancelled', 'failed')),
  content TEXT NOT NULL,
  model_snapshot TEXT,
  input_tokens INTEGER CHECK (input_tokens IS NULL OR input_tokens >= 0),
  output_tokens INTEGER CHECK (output_tokens IS NULL OR output_tokens >= 0),
  context_limit INTEGER CHECK (context_limit IS NULL OR context_limit > 0),
  trimmed_turns INTEGER NOT NULL DEFAULT 0 CHECK (trimmed_turns >= 0),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE(conversation_id, sequence)
);
CREATE INDEX idx_ai_chat_messages_conversation_sequence
  ON ai_chat_messages(conversation_id, sequence DESC);

CREATE TABLE ai_chat_attachments (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  message_id TEXT REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
  storage_key TEXT NOT NULL UNIQUE,
  file_name TEXT NOT NULL,
  media_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL CHECK (byte_size >= 0 AND byte_size <= 5242880),
  kind TEXT NOT NULL CHECK (kind IN ('image', 'text')),
  state TEXT NOT NULL DEFAULT 'staged' CHECK (state IN ('staged', 'attached')),
  created_at TEXT NOT NULL
);
CREATE INDEX idx_ai_chat_attachments_conversation
  ON ai_chat_attachments(conversation_id, message_id);
CREATE INDEX idx_ai_chat_attachments_staged
  ON ai_chat_attachments(state, created_at);
