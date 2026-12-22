-- Existing entries and their schema remain available to older app versions.
UPDATE ai_memory_events SET state='cancelled',lease=NULL
WHERE state IN ('pending','running','deferred','failed');
ALTER TABLE ai_memory_settings ADD COLUMN file_revision INTEGER NOT NULL DEFAULT 0;

DROP TRIGGER ai_memory_source_removed;
CREATE TABLE ai_memory_revoked_sources (source TEXT PRIMARY KEY);
CREATE TRIGGER ai_memory_file_source_removed AFTER DELETE ON ai_chat_messages
WHEN OLD.role='user'
BEGIN
  INSERT OR IGNORE INTO ai_memory_revoked_sources VALUES (OLD.id);
END;
