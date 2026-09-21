CREATE TABLE vector_database_configs (
  engine TEXT PRIMARY KEY CHECK (engine IN ('postgresql', 'qdrant', 'milvus')),
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
  schema_version INTEGER NOT NULL DEFAULT 1 CHECK (schema_version = 1),
  config_json TEXT NOT NULL CHECK (json_valid(config_json)),
  protected_secret BLOB,
  test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (test_status IN ('untested', 'healthy', 'warning', 'failed')),
  last_tested_at TEXT,
  last_latency_ms INTEGER,
  last_result_code TEXT,
  last_result_message TEXT,
  test_details_json TEXT NOT NULL DEFAULT '{}'
    CHECK (json_valid(test_details_json)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE vector_database_preferences (
  singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
  default_engine TEXT REFERENCES vector_database_configs(engine) ON DELETE SET NULL,
  updated_at TEXT NOT NULL
);

INSERT INTO vector_database_preferences (singleton_id, default_engine, updated_at)
VALUES (1, NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
