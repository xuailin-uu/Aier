CREATE TABLE mcp_plugins_with_direct_source (
  id TEXT PRIMARY KEY,
  market_identifier TEXT NOT NULL UNIQUE,
  canonical_name TEXT NOT NULL,
  display_name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  icon TEXT,
  source TEXT NOT NULL CHECK (source IN ('officialRegistry', 'curated', 'lobeHub', 'direct')),
  repository_url TEXT,
  version TEXT NOT NULL,
  install_kind TEXT NOT NULL CHECK (install_kind IN ('remote', 'npm', 'mcpb', 'docker')),
  transport TEXT NOT NULL CHECK (transport IN ('streamableHttp', 'legacySse', 'stdio')),
  install_spec_json TEXT NOT NULL CHECK (json_valid(install_spec_json)),
  config_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(config_json)),
  protected_secrets BLOB NOT NULL,
  artifact_path TEXT,
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (test_status IN ('untested', 'healthy', 'failed', 'authRequired')),
  last_tested_at TEXT,
  last_latency_ms INTEGER,
  last_error_code TEXT,
  last_error_message TEXT,
  server_name TEXT,
  server_version TEXT,
  protocol_version TEXT,
  capability_snapshot_json TEXT NOT NULL DEFAULT '{"tools":[],"prompts":[],"resources":[]}'
    CHECK (json_valid(capability_snapshot_json)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

INSERT INTO mcp_plugins_with_direct_source SELECT * FROM mcp_plugins;
DROP TABLE mcp_plugins;
ALTER TABLE mcp_plugins_with_direct_source RENAME TO mcp_plugins;

CREATE INDEX idx_mcp_plugins_updated_at ON mcp_plugins(updated_at DESC);
CREATE INDEX idx_mcp_plugins_enabled ON mcp_plugins(enabled, updated_at DESC);

CREATE TRIGGER limit_mcp_plugins_before_insert
BEFORE INSERT ON mcp_plugins
WHEN (SELECT COUNT(*) FROM mcp_plugins) >= 512
BEGIN
  SELECT RAISE(ABORT, 'mcp_plugins_limit');
END;
