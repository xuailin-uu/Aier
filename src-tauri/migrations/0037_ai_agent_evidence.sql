CREATE TABLE ai_agent_evidence (
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    call_id TEXT NOT NULL,
    content TEXT NOT NULL,
    PRIMARY KEY (task_id, call_id)
);

CREATE TABLE ai_agent_model_usage (
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    step INTEGER NOT NULL,
    is_summary INTEGER NOT NULL DEFAULT 0 CHECK (is_summary IN (0,1)),
    outcome TEXT NOT NULL DEFAULT 'started' CHECK (outcome IN ('started','completed','failed')),
    input_tokens INTEGER,
    output_tokens INTEGER,
    PRIMARY KEY (task_id, step)
);
