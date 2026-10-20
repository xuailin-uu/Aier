-- Original bytes and metadata are owned by the knowledge base; previews are read on demand.
CREATE TABLE knowledge_documents (
    id TEXT PRIMARY KEY NOT NULL,
    knowledge_base_id TEXT NOT NULL REFERENCES knowledge_bases(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL CHECK(length(relative_path) BETWEEN 1 AND 1024),
    size INTEGER NOT NULL CHECK(size BETWEEN 1 AND 33554432),
    metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json)),
    content BLOB NOT NULL CHECK(length(content) = size),
    parsed_text TEXT CHECK(parsed_text IS NULL OR length(CAST(parsed_text AS BLOB)) <= 4194304),
    vector_target TEXT CHECK(vector_target IS NULL OR json_valid(vector_target)),
    updated_at TEXT NOT NULL,
    UNIQUE(knowledge_base_id, relative_path)
);
CREATE INDEX knowledge_documents_base_updated ON knowledge_documents(knowledge_base_id, updated_at DESC, id);
