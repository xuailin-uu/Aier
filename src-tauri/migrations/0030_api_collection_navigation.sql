-- URLs remain protected, including credentials embedded in a query string.
-- Separate bounded URL blobs keep search independent of future large script/body payloads.
CREATE TABLE api_collection_urls (
    node_id TEXT PRIMARY KEY NOT NULL REFERENCES api_collection_nodes(id) ON DELETE CASCADE,
    protected_url BLOB NOT NULL CHECK(length(protected_url) <= 32768)
);

-- Recent metadata mutations are replayable after a lost IPC response. No URL or secret is stored here.
CREATE TABLE api_collection_mutations (
    id TEXT PRIMARY KEY NOT NULL,
    fingerprint TEXT NOT NULL,
    result_json TEXT NOT NULL CHECK(length(result_json) <= 16384)
);
