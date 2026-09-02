CREATE TABLE ai_chat_messages_v2 (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  sequence INTEGER NOT NULL CHECK (sequence >= 0),
  role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
  status TEXT NOT NULL DEFAULT 'completed'
    CHECK (status IN ('streaming', 'completed', 'cancelled', 'failed')),
  generation_kind TEXT NOT NULL DEFAULT 'chat'
    CHECK (generation_kind IN ('chat', 'imageGeneration', 'translation')),
  content TEXT NOT NULL,
  model_snapshot TEXT,
  input_tokens INTEGER CHECK (input_tokens IS NULL OR input_tokens >= 0),
  output_tokens INTEGER CHECK (output_tokens IS NULL OR output_tokens >= 0),
  context_limit INTEGER CHECK (context_limit IS NULL OR context_limit > 0),
  trimmed_turns INTEGER NOT NULL DEFAULT 0 CHECK (trimmed_turns >= 0),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  web_search_json TEXT CHECK (web_search_json IS NULL OR json_valid(web_search_json)),
  UNIQUE(conversation_id, sequence)
);

INSERT INTO ai_chat_messages_v2(
  id, conversation_id, sequence, role, status, generation_kind, content,
  model_snapshot, input_tokens, output_tokens, context_limit, trimmed_turns,
  created_at, updated_at, web_search_json
)
SELECT
  id, conversation_id, sequence, role, status, generation_kind, content,
  model_snapshot, input_tokens, output_tokens, context_limit, trimmed_turns,
  created_at, updated_at, web_search_json
FROM ai_chat_messages;

-- Before this migration, translations were the only completed assistant messages
-- appended without a model snapshot. Backfill both sides of those exchanges so
-- their toolbar actions remain correct after upgrading.
UPDATE ai_chat_messages_v2
SET generation_kind = 'translation'
WHERE generation_kind = 'chat'
  AND role = 'assistant'
  AND status = 'completed'
  AND model_snapshot IS NULL
  AND input_tokens IS NULL
  AND output_tokens IS NULL
  AND context_limit IS NULL
  AND web_search_json IS NULL
  AND EXISTS (
    SELECT 1
    FROM ai_chat_messages_v2 AS original
    WHERE original.conversation_id = ai_chat_messages_v2.conversation_id
      AND original.sequence = ai_chat_messages_v2.sequence - 1
      AND original.role = 'user'
      AND original.generation_kind = 'chat'
  );

UPDATE ai_chat_messages_v2
SET generation_kind = 'translation'
WHERE generation_kind = 'chat'
  AND role = 'user'
  AND EXISTS (
    SELECT 1
    FROM ai_chat_messages_v2 AS translated
    WHERE translated.conversation_id = ai_chat_messages_v2.conversation_id
      AND translated.sequence = ai_chat_messages_v2.sequence + 1
      AND translated.role = 'assistant'
      AND translated.generation_kind = 'translation'
  );

CREATE TABLE ai_chat_attachments_v3 (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
  message_id TEXT REFERENCES ai_chat_messages_v2(id) ON DELETE CASCADE,
  storage_key TEXT NOT NULL UNIQUE,
  file_name TEXT NOT NULL,
  media_type TEXT NOT NULL,
  byte_size INTEGER NOT NULL CHECK (byte_size >= 0 AND byte_size <= 20971520),
  kind TEXT NOT NULL CHECK (kind IN ('image', 'text')),
  state TEXT NOT NULL DEFAULT 'staged' CHECK (state IN ('staged', 'attached')),
  created_at TEXT NOT NULL
);

INSERT INTO ai_chat_attachments_v3(
  id, conversation_id, message_id, storage_key, file_name, media_type,
  byte_size, kind, state, created_at
)
SELECT
  id, conversation_id, message_id, storage_key, file_name, media_type,
  byte_size, kind, state, created_at
FROM ai_chat_attachments;

DROP TABLE ai_chat_attachments;
DROP TABLE ai_chat_messages;
ALTER TABLE ai_chat_messages_v2 RENAME TO ai_chat_messages;
ALTER TABLE ai_chat_attachments_v3 RENAME TO ai_chat_attachments;

CREATE INDEX idx_ai_chat_messages_conversation_sequence
  ON ai_chat_messages(conversation_id, sequence DESC);
CREATE INDEX idx_ai_chat_attachments_conversation
  ON ai_chat_attachments(conversation_id, message_id);
CREATE INDEX idx_ai_chat_attachments_staged
  ON ai_chat_attachments(state, created_at);

DELETE FROM ai_chat_search_documents
WHERE document_id LIKE 'message:%';

INSERT INTO ai_chat_search_documents(conversation_id, document_id, title, content)
SELECT conversation_id, 'message:' || id, '', (
  WITH RECURSIVE prefix(low, high) AS (
    SELECT 0, min(length(content), 32768)
    UNION ALL
    SELECT
      CASE
        WHEN length(CAST(substr(content, 1, (low + high + 1) / 2) AS BLOB)) <= 32768
          THEN (low + high + 1) / 2
        ELSE low
      END,
      CASE
        WHEN length(CAST(substr(content, 1, (low + high + 1) / 2) AS BLOB)) <= 32768
          THEN high
        ELSE (low + high + 1) / 2 - 1
      END
    FROM prefix
    WHERE low < high
  )
  SELECT substr(content, 1, low) FROM prefix ORDER BY low DESC LIMIT 1
)
FROM ai_chat_messages;

CREATE TRIGGER ai_chat_search_message_insert
AFTER INSERT ON ai_chat_messages
BEGIN
  INSERT INTO ai_chat_search_documents(conversation_id, document_id, title, content)
  VALUES (NEW.conversation_id, 'message:' || NEW.id, '', (
    WITH RECURSIVE prefix(low, high) AS (
      SELECT 0, min(length(NEW.content), 32768)
      UNION ALL
      SELECT
        CASE
          WHEN length(CAST(substr(NEW.content, 1, (low + high + 1) / 2) AS BLOB)) <= 32768
            THEN (low + high + 1) / 2
          ELSE low
        END,
        CASE
          WHEN length(CAST(substr(NEW.content, 1, (low + high + 1) / 2) AS BLOB)) <= 32768
            THEN high
          ELSE (low + high + 1) / 2 - 1
        END
      FROM prefix
      WHERE low < high
    )
    SELECT substr(NEW.content, 1, low) FROM prefix ORDER BY low DESC LIMIT 1
  ));
END;

CREATE TRIGGER ai_chat_search_message_content_update
AFTER UPDATE OF content ON ai_chat_messages
WHEN substr(CAST(OLD.content AS BLOB), 1, 32768)
  IS NOT substr(CAST(NEW.content AS BLOB), 1, 32768)
BEGIN
  UPDATE ai_chat_search_documents
  SET content = (
    WITH RECURSIVE prefix(low, high) AS (
      SELECT 0, min(length(NEW.content), 32768)
      UNION ALL
      SELECT
        CASE
          WHEN length(CAST(substr(NEW.content, 1, (low + high + 1) / 2) AS BLOB)) <= 32768
            THEN (low + high + 1) / 2
          ELSE low
        END,
        CASE
          WHEN length(CAST(substr(NEW.content, 1, (low + high + 1) / 2) AS BLOB)) <= 32768
            THEN high
          ELSE (low + high + 1) / 2 - 1
        END
      FROM prefix
      WHERE low < high
    )
    SELECT substr(NEW.content, 1, low) FROM prefix ORDER BY low DESC LIMIT 1
  )
  WHERE document_id = 'message:' || NEW.id;
END;

CREATE TRIGGER ai_chat_search_message_delete
AFTER DELETE ON ai_chat_messages
BEGIN
  DELETE FROM ai_chat_search_documents WHERE document_id = 'message:' || OLD.id;
END;
