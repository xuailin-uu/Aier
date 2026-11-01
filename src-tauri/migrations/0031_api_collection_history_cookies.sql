CREATE TABLE api_collection_history (
  id TEXT PRIMARY KEY,
  collection_id TEXT NOT NULL REFERENCES api_collection_nodes(id) ON DELETE CASCADE,
  node_id TEXT REFERENCES api_collection_nodes(id) ON DELETE SET NULL,
  node_name TEXT NOT NULL CHECK (length(node_name) BETWEEN 1 AND 128),
  method TEXT NOT NULL CHECK (method IN ('GET','POST','PUT','PATCH','DELETE','HEAD','OPTIONS','CONNECT','TRACE')),
  target TEXT NOT NULL CHECK (length(target) <= 1024),
  state TEXT NOT NULL CHECK (state IN ('completed','failed','cancelled')),
  status INTEGER CHECK (status BETWEEN 100 AND 599),
  started_at TEXT NOT NULL,
  duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
  received_bytes INTEGER NOT NULL CHECK (received_bytes >= 0),
  schema_version INTEGER NOT NULL CHECK (schema_version = 1),
  protected_url BLOB NOT NULL CHECK (length(protected_url) <= 49152),
  protected_payload BLOB NOT NULL CHECK (length(protected_payload) <= 1048576)
);
CREATE INDEX api_collection_history_page ON api_collection_history(collection_id, started_at DESC, id DESC);
CREATE INDEX api_collection_history_age ON api_collection_history(started_at, id);

CREATE TABLE api_collection_cookies (
  id TEXT PRIMARY KEY,
  collection_id TEXT NOT NULL REFERENCES api_collection_nodes(id) ON DELETE CASCADE,
  updated_at TEXT NOT NULL,
  schema_version INTEGER NOT NULL CHECK (schema_version = 1),
  protected_payload BLOB NOT NULL CHECK (length(protected_payload) <= 32768)
);
CREATE INDEX api_collection_cookie_owner ON api_collection_cookies(collection_id, id);
CREATE INDEX api_collection_cookie_age ON api_collection_cookies(updated_at, id);
