PRAGMA foreign_keys = ON;

CREATE TABLE terminal_workspace (
  singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
  schema_version INTEGER NOT NULL,
  protected_snapshot BLOB NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE terminal_command_blocks (
  id TEXT PRIMARY KEY,
  pane_id TEXT NOT NULL,
  sequence INTEGER NOT NULL,
  shell_kind TEXT NOT NULL,
  state TEXT NOT NULL,
  exit_code INTEGER,
  started_at TEXT NOT NULL,
  finished_at TEXT,
  duration_ms INTEGER,
  protected_payload BLOB NOT NULL,
  stored_bytes INTEGER NOT NULL,
  truncated INTEGER NOT NULL DEFAULT 0 CHECK (truncated IN (0, 1)),
  created_at TEXT NOT NULL,
  UNIQUE (pane_id, sequence)
);

CREATE INDEX idx_terminal_blocks_pane_sequence
  ON terminal_command_blocks (pane_id, sequence DESC);
CREATE INDEX idx_terminal_blocks_created_at
  ON terminal_command_blocks (created_at ASC);

CREATE TABLE terminal_recent_commands (
  id TEXT PRIMARY KEY,
  shell_kind TEXT NOT NULL,
  protected_command BLOB NOT NULL,
  used_at TEXT NOT NULL
);

CREATE INDEX idx_terminal_recent_used_at
  ON terminal_recent_commands (used_at DESC);

CREATE TABLE file_recovery_entries (
  id TEXT PRIMARY KEY,
  provider_kind TEXT NOT NULL,
  protected_metadata BLOB NOT NULL,
  created_at TEXT NOT NULL
);
