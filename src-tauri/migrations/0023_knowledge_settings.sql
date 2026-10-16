CREATE TABLE knowledge_base_settings (
    knowledge_base_id TEXT PRIMARY KEY NOT NULL REFERENCES knowledge_bases(id) ON DELETE CASCADE,
    schema_version INTEGER NOT NULL CHECK(schema_version = 1),
    settings_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
