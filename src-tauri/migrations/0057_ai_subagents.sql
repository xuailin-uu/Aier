-- A conversation owns the cursor. Removing an old message must not rewind it.
CREATE TABLE ai_subagent_clock (
    thread_id TEXT PRIMARY KEY REFERENCES ai_chat_conversations(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK (seq >= 0)
);

CREATE TABLE ai_subagent_branches (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('researcher', 'context-reader', 'verifier', 'general-purpose')),
    context TEXT NOT NULL CHECK (json_valid(context)),
    seed TEXT NOT NULL
);
CREATE INDEX ai_subagent_branch_task ON ai_subagent_branches(task_id);

CREATE TABLE ai_subagent_runs (
    run_id TEXT PRIMARY KEY,
    branch_id TEXT NOT NULL REFERENCES ai_subagent_branches(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    seq INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'cancelling', 'succeeded', 'failed', 'interrupted', 'paused')),
    prompt TEXT NOT NULL,
    description TEXT,
    parent_call TEXT,
    lease_task TEXT,
    attempt INTEGER,
    generation INTEGER NOT NULL DEFAULT 0,
    checkpoint TEXT,
    seen INTEGER NOT NULL DEFAULT 0,
    result TEXT,
    delivered INTEGER NOT NULL DEFAULT 0,
    UNIQUE (branch_id, ordinal)
);
CREATE UNIQUE INDEX ai_subagent_active ON ai_subagent_runs(branch_id) WHERE state IN ('running','cancelling');
CREATE UNIQUE INDEX ai_subagent_parent ON ai_subagent_runs(lease_task, attempt, parent_call);

CREATE TABLE ai_subagent_mail (
    run_id TEXT NOT NULL REFERENCES ai_subagent_runs(run_id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    message_id TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
);

CREATE TABLE ai_subagent_receipts (
    thread_id TEXT NOT NULL REFERENCES ai_subagent_clock(thread_id) ON DELETE CASCADE,
    operation_id TEXT NOT NULL,
    digest TEXT NOT NULL,
    run_id TEXT NOT NULL REFERENCES ai_subagent_runs(run_id) ON DELETE CASCADE,
    response TEXT NOT NULL,
    PRIMARY KEY (thread_id, operation_id)
);

-- Shared by journal reads, tool authorization and sidebar commands. A conversation
-- can move to another group without changing its id.
CREATE VIEW ai_subagent_authorized_tasks AS
SELECT a.task_id, a.thread_id, a.options, a.attempts, a.assistant_id
FROM ai_agent_runs a
JOIN ai_chat_conversations c ON c.id=a.thread_id
LEFT JOIN ai_chat_groups g ON c.group_id=g.id
WHERE c.group_id IS json_extract(a.options,'$.group')
  AND g.project_directory IS json_extract(a.options,'$.directories.project.path')
  AND g.directory_identity IS json_extract(a.options,'$.directories.project.identity')
  AND json(g.remote_project) IS json_extract(a.options,'$.directories.remote_project')
  AND (g.remote_project IS NOT NULL OR (
      c.additional_directory IS json_extract(a.options,'$.directories.additional.path')
      AND c.additional_directory_identity IS json_extract(a.options,'$.directories.additional.identity')
  ));

-- Reconnect cursors address transactions. A transaction can also pause several
-- FIFO successors. Keep one entry per affected run, with no tool payload.
CREATE TABLE ai_subagent_events (
    run_id TEXT NOT NULL REFERENCES ai_subagent_runs(run_id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    state TEXT NOT NULL,
    seen INTEGER NOT NULL,
    delivered INTEGER NOT NULL,
    PRIMARY KEY (run_id, seq)
);
CREATE TRIGGER ai_subagent_started AFTER INSERT ON ai_subagent_runs BEGIN
    INSERT INTO ai_subagent_events VALUES (NEW.run_id,NEW.seq,NEW.state,NEW.seen,NEW.delivered);
END;
CREATE TRIGGER ai_subagent_advanced AFTER UPDATE OF seq ON ai_subagent_runs WHEN OLD.seq <> NEW.seq BEGIN
    INSERT INTO ai_subagent_events VALUES (NEW.run_id,NEW.seq,NEW.state,NEW.seen,NEW.delivered);
END;
