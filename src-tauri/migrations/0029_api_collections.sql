CREATE TABLE api_collection_nodes (
  id TEXT PRIMARY KEY,
  collection_id TEXT NOT NULL REFERENCES api_collection_nodes(id) ON DELETE CASCADE,
  parent_id TEXT REFERENCES api_collection_nodes(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('collection', 'folder', 'http', 'websocket')),
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
  method TEXT CHECK (method IN ('GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS', 'CONNECT', 'TRACE')),
  position INTEGER NOT NULL DEFAULT 0,
  revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  CHECK ((kind = 'collection' AND parent_id IS NULL AND collection_id = id)
      OR (kind != 'collection' AND parent_id IS NOT NULL AND collection_id != id))
);

CREATE UNIQUE INDEX api_collection_sibling_name
  ON api_collection_nodes(COALESCE(parent_id, ''), name COLLATE NOCASE);
CREATE INDEX api_collection_children
  ON api_collection_nodes(parent_id, position, id);
CREATE INDEX api_collection_members
  ON api_collection_nodes(collection_id, id);

CREATE TABLE api_collection_definitions (
  node_id TEXT PRIMARY KEY REFERENCES api_collection_nodes(id) ON DELETE CASCADE,
  schema_version INTEGER NOT NULL CHECK (schema_version = 1),
  protected_payload BLOB NOT NULL CHECK (length(protected_payload) <= 3145728)
);
