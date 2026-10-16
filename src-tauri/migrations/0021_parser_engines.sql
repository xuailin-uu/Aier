CREATE TABLE parser_engine_configs (
  engine TEXT PRIMARY KEY CHECK (engine IN ('markitdown', 'mineru')),
  schema_version INTEGER NOT NULL DEFAULT 1 CHECK (schema_version = 1),
  config_json TEXT NOT NULL CHECK (json_valid(config_json)),
  protected_secret BLOB,
  test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (test_status IN ('untested', 'healthy', 'failed')),
  last_tested_at TEXT,
  last_latency_ms INTEGER,
  last_result_code TEXT,
  last_result_message TEXT,
  last_result_details TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

INSERT INTO parser_engine_configs (
  engine,
  schema_version,
  config_json,
  test_status,
  created_at,
  updated_at
)
VALUES
  (
    'markitdown',
    1,
    '{"executablePath":"markitdown","timeoutSeconds":30}',
    'untested',
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  ),
  (
    'mineru',
    1,
    '{"mode":"local","executablePath":"mineru","apiBaseUrl":"http://127.0.0.1:8000","tier":"standard","timeoutSeconds":30}',
    'untested',
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
  );
