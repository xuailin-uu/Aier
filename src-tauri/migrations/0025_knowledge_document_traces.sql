CREATE TABLE knowledge_document_traces (
    id TEXT PRIMARY KEY NOT NULL,
    document_id TEXT NOT NULL REFERENCES knowledge_documents(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    status TEXT NOT NULL CHECK(status IN ('waiting','processing','completed','failed','cancelled')),
    trace_json TEXT NOT NULL CHECK(json_valid(trace_json) AND length(CAST(trace_json AS BLOB)) <= 65536),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX knowledge_document_traces_document ON knowledge_document_traces(document_id, attempt DESC);
CREATE INDEX knowledge_document_traces_retention ON knowledge_document_traces(status, created_at);
