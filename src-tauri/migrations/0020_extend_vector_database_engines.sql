CREATE TABLE vector_database_configs_v2 (
  engine TEXT PRIMARY KEY CHECK (
    engine IN ('postgresql', 'qdrant', 'milvus', 'weaviate', 'elasticsearch')
  ),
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

INSERT INTO vector_database_configs_v2 (
  engine,
  name,
  schema_version,
  config_json,
  protected_secret,
  test_status,
  last_tested_at,
  last_latency_ms,
  last_result_code,
  last_result_message,
  test_details_json,
  created_at,
  updated_at
)
SELECT
  engine,
  name,
  schema_version,
  config_json,
  protected_secret,
  test_status,
  last_tested_at,
  last_latency_ms,
  last_result_code,
  last_result_message,
  test_details_json,
  created_at,
  updated_at
FROM vector_database_configs;

CREATE TABLE vector_database_preferences_v2 (
  singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
  default_engine TEXT REFERENCES vector_database_configs_v2(engine) ON DELETE SET NULL,
  updated_at TEXT NOT NULL
);

INSERT INTO vector_database_preferences_v2 (singleton_id, default_engine, updated_at)
SELECT singleton_id, default_engine, updated_at
FROM vector_database_preferences;

DROP TABLE vector_database_preferences;
DROP TABLE vector_database_configs;

ALTER TABLE vector_database_configs_v2 RENAME TO vector_database_configs;
ALTER TABLE vector_database_preferences_v2 RENAME TO vector_database_preferences;
