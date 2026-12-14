-- One database belongs to the current desktop profile. Project keys include the bound directory identity.
CREATE TABLE ai_memory_settings (
  id INTEGER PRIMARY KEY CHECK(id=1), recall INTEGER NOT NULL DEFAULT 1,
  contribute INTEGER NOT NULL DEFAULT 0, epoch INTEGER NOT NULL DEFAULT 0,
  input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
  requests INTEGER NOT NULL DEFAULT 0, swept_at INTEGER NOT NULL DEFAULT 0
);
INSERT INTO ai_memory_settings (id) VALUES(1);
CREATE TABLE ai_memory_events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  source TEXT NOT NULL UNIQUE REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
  reply TEXT NOT NULL REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
  scope TEXT NOT NULL, model TEXT NOT NULL, provider TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending', cursor INTEGER NOT NULL DEFAULT 0,
  attempts INTEGER NOT NULL DEFAULT 0, lease TEXT, due INTEGER NOT NULL,
  error TEXT, created INTEGER NOT NULL
);
CREATE INDEX ai_memory_due ON ai_memory_events(state,due,seq);
CREATE INDEX ai_memory_reply ON ai_memory_events(reply);
CREATE TABLE ai_memory_entries (
  id TEXT PRIMARY KEY, scope TEXT NOT NULL, topic TEXT NOT NULL,
  rule TEXT NOT NULL, kind TEXT NOT NULL, state TEXT NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1, cycle INTEGER NOT NULL DEFAULT 1,
  locked INTEGER NOT NULL DEFAULT 0, confirmed INTEGER NOT NULL,
  last_use INTEGER, unused INTEGER NOT NULL DEFAULT 0, uses INTEGER NOT NULL DEFAULT 0,
  archived INTEGER, expires INTEGER, last_seq INTEGER NOT NULL, updated INTEGER NOT NULL,
  UNIQUE(scope,topic)
);
CREATE INDEX ai_memory_lookup ON ai_memory_entries(scope,state,updated);
CREATE VIRTUAL TABLE ai_memory_search USING fts5(id UNINDEXED, topic, rule, tokenize='trigram');
CREATE TRIGGER ai_memory_index_insert AFTER INSERT ON ai_memory_entries BEGIN
  INSERT INTO ai_memory_search(rowid,id,topic,rule) VALUES(NEW.rowid,NEW.id,NEW.topic,NEW.rule);
END;
CREATE TRIGGER ai_memory_index_delete AFTER DELETE ON ai_memory_entries BEGIN
  DELETE FROM ai_memory_search WHERE rowid=OLD.rowid;
END;
CREATE TRIGGER ai_memory_index_update AFTER UPDATE OF topic,rule ON ai_memory_entries BEGIN
  DELETE FROM ai_memory_search WHERE rowid=OLD.rowid;
  INSERT INTO ai_memory_search(rowid,id,topic,rule) VALUES(NEW.rowid,NEW.id,NEW.topic,NEW.rule);
END;
CREATE TABLE ai_memory_evidence (
  entry TEXT NOT NULL REFERENCES ai_memory_entries(id) ON DELETE CASCADE,
  cycle INTEGER NOT NULL, source TEXT NOT NULL, direction TEXT NOT NULL,
  PRIMARY KEY(entry,cycle,source)
);
CREATE INDEX ai_memory_origin ON ai_memory_evidence(source);

-- Withdraw inferred preferences in the same transaction as the source message.
-- User-saved or locked rules have a separate lifetime.
CREATE TRIGGER ai_memory_source_removed AFTER DELETE ON ai_chat_messages
WHEN OLD.role='user' AND EXISTS(SELECT 1 FROM ai_memory_evidence WHERE source=OLD.id)
BEGIN
  UPDATE ai_memory_entries SET state='candidate', revision=revision+1,
    kind=CASE WHEN kind='confirmed' THEN 'correction' ELSE kind END
    WHERE locked=0 AND state='active' AND kind IN ('confirmed','hint')
      AND id IN (SELECT entry FROM ai_memory_evidence WHERE source=OLD.id)
      AND (SELECT count(*) FROM ai_memory_evidence v
        WHERE v.entry=ai_memory_entries.id AND v.cycle=ai_memory_entries.cycle
          AND v.source<>OLD.id AND v.direction=CASE WHEN ai_memory_entries.kind='confirmed' THEN 'same' ELSE 'hint' END)<2;
  DELETE FROM ai_memory_entries WHERE locked=0 AND kind<>'explicit'
      AND id IN (SELECT entry FROM ai_memory_evidence WHERE source=OLD.id)
      AND NOT EXISTS(SELECT 1 FROM ai_memory_evidence v
        WHERE v.entry=ai_memory_entries.id AND v.cycle=ai_memory_entries.cycle
          AND v.source<>OLD.id AND v.direction<>'opposite');
  DELETE FROM ai_memory_evidence WHERE source=OLD.id;
  UPDATE ai_memory_settings SET epoch=epoch+1;
END;

CREATE TABLE ai_memory_operations (
  event INTEGER NOT NULL REFERENCES ai_memory_events(seq) ON DELETE CASCADE,
  part INTEGER NOT NULL, item INTEGER NOT NULL, entry TEXT, revision INTEGER, result TEXT NOT NULL,
  PRIMARY KEY(event,part,item)
);
CREATE TABLE ai_memory_barriers (
  fingerprint TEXT PRIMARY KEY, through_seq INTEGER NOT NULL
);
CREATE TABLE ai_memory_usage (
  reply TEXT NOT NULL REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
  entry TEXT NOT NULL REFERENCES ai_memory_entries(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL, state TEXT NOT NULL, updated INTEGER NOT NULL, evidence_call TEXT,
  PRIMARY KEY(reply,entry,revision)
);
CREATE INDEX ai_memory_used ON ai_memory_usage(entry,revision);
