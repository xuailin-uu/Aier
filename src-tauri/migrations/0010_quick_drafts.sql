CREATE TABLE quick_drafts (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    file_path TEXT,
    encoding TEXT NOT NULL DEFAULT 'utf8',
    file_dirty INTEGER NOT NULL DEFAULT 0 CHECK (file_dirty IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    saved_at TEXT
);

CREATE INDEX idx_quick_drafts_updated_at
    ON quick_drafts(updated_at DESC, id ASC);
