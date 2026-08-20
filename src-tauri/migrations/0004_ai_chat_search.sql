CREATE VIRTUAL TABLE ai_chat_search_documents USING fts5(
  conversation_id UNINDEXED,
  document_id UNINDEXED,
  title,
  content,
  tokenize = 'trigram case_sensitive 0'
);

INSERT INTO ai_chat_search_documents(conversation_id, document_id, title, content)
SELECT id, 'conversation:' || id, title, ''
FROM ai_chat_conversations;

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

CREATE TRIGGER ai_chat_search_conversation_insert
AFTER INSERT ON ai_chat_conversations
BEGIN
  INSERT INTO ai_chat_search_documents(conversation_id, document_id, title, content)
  VALUES (NEW.id, 'conversation:' || NEW.id, NEW.title, '');
END;

CREATE TRIGGER ai_chat_search_conversation_title_update
AFTER UPDATE OF title ON ai_chat_conversations
WHEN OLD.title IS NOT NEW.title
BEGIN
  UPDATE ai_chat_search_documents
  SET title = NEW.title
  WHERE document_id = 'conversation:' || NEW.id;
END;

CREATE TRIGGER ai_chat_search_conversation_delete
AFTER DELETE ON ai_chat_conversations
BEGIN
  DELETE FROM ai_chat_search_documents WHERE conversation_id = OLD.id;
END;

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
