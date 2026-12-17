-- The parent run owns all work and the storage quota. Never store credentials or raw requests.
CREATE TABLE ai_agent_jobs (
    task_id TEXT NOT NULL REFERENCES ai_agent_runs(task_id) ON DELETE CASCADE,
    handle TEXT NOT NULL,
    parent_call TEXT NOT NULL,
    spec TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('accepted','received','completed','failed','cancelled','consumed')),
    payload TEXT,
    report TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (task_id, handle)
);
CREATE TABLE ai_agent_download_parts (
    task_id TEXT NOT NULL,
    handle TEXT NOT NULL,
    offset INTEGER NOT NULL CHECK(offset>=0),
    etag TEXT NOT NULL,
    digest TEXT NOT NULL,
    content BLOB NOT NULL,
    PRIMARY KEY (task_id, handle, offset),
    FOREIGN KEY (task_id,handle) REFERENCES ai_agent_jobs(task_id,handle) ON DELETE CASCADE
);
