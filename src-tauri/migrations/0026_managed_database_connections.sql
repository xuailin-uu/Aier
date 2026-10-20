CREATE TABLE managed_database_connections (
    id TEXT PRIMARY KEY NOT NULL,
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    name TEXT NOT NULL COLLATE NOCASE UNIQUE,
    config_json TEXT NOT NULL CHECK (json_valid(config_json)),
    protected_password BLOB,
    updated_at TEXT NOT NULL
);
CREATE TRIGGER managed_database_connection_limit
BEFORE INSERT ON managed_database_connections
WHEN (SELECT COUNT(*) FROM managed_database_connections) >= 64
BEGIN
    SELECT RAISE(ABORT, 'managed database connection limit');
END;
