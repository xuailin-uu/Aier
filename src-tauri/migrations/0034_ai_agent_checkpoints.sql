ALTER TABLE ai_chat_messages ADD COLUMN todos_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE ai_chat_messages ADD COLUMN agent_task_id TEXT;
ALTER TABLE ai_chat_messages ADD COLUMN agent_failure_code TEXT;

CREATE TABLE ai_agent_runs (
    task_id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
    assistant_id TEXT NOT NULL REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES ai_chat_messages(id) ON DELETE CASCADE,
    options TEXT NOT NULL,
    model_calls INTEGER NOT NULL DEFAULT 0,
    tool_calls INTEGER NOT NULL DEFAULT 0,
    charged_bytes INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX ai_agent_runs_message ON ai_agent_runs(assistant_id);

CREATE TABLE ai_agent_checkpoints (
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    parent TEXT,
    data TEXT NOT NULL,
    PRIMARY KEY(task_id, id)
);
-- LangGraph may submit a pending write while the corresponding checkpoint is in flight.
CREATE TABLE ai_agent_pending_writes (
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    checkpoint_id TEXT NOT NULL,
    graph_task TEXT NOT NULL,
    idx INTEGER NOT NULL,
    path TEXT NOT NULL,
    channel TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY(task_id, checkpoint_id, graph_task, idx)
);
CREATE TABLE ai_agent_operations (
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    call_id TEXT NOT NULL,
    name TEXT NOT NULL,
    arguments TEXT NOT NULL,
    receipt TEXT,
    PRIMARY KEY(task_id, call_id)
);

CREATE INDEX ai_chat_messages_agent_task ON ai_chat_messages(agent_task_id) WHERE agent_task_id IS NOT NULL;

-- Charge writes in the same transaction as the data. Removing a conversation returns its budget.
CREATE TABLE ai_agent_storage_budget (id INTEGER PRIMARY KEY CHECK (id=1), used_bytes INTEGER NOT NULL);
INSERT INTO ai_agent_storage_budget VALUES (1,0);
CREATE TRIGGER ai_agent_run_charge AFTER UPDATE OF charged_bytes ON ai_agent_runs BEGIN
    UPDATE ai_agent_storage_budget SET used_bytes=used_bytes+NEW.charged_bytes-OLD.charged_bytes WHERE id=1;
END;
CREATE TRIGGER ai_agent_run_release AFTER DELETE ON ai_agent_runs BEGIN
    UPDATE ai_agent_storage_budget SET used_bytes=used_bytes-OLD.charged_bytes WHERE id=1;
END;
