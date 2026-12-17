-- Opaque installation identifier for OAuth dynamic client registration, unrelated to login identity.
CREATE TABLE ai_oauth_host (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    host_id TEXT NOT NULL
);
