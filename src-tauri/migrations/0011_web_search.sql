CREATE TABLE web_search_providers (
  provider TEXT PRIMARY KEY CHECK (provider IN ('tavily', 'serpApi', 'exa')),
  protected_api_key BLOB,
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (test_status IN ('untested', 'success', 'failed')),
  last_tested_at TEXT,
  updated_at TEXT NOT NULL
);

INSERT INTO web_search_providers (provider, updated_at) VALUES
  ('tavily', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  ('serpApi', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  ('exa', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE web_search_settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  default_provider TEXT REFERENCES web_search_providers(provider),
  result_limit INTEGER NOT NULL DEFAULT 10 CHECK (result_limit BETWEEN 1 AND 20),
  search_timeout_ms INTEGER NOT NULL DEFAULT 10000
    CHECK (search_timeout_ms BETWEEN 1000 AND 60000),
  max_sources_for_llm INTEGER NOT NULL DEFAULT 6
    CHECK (max_sources_for_llm BETWEEN 1 AND 20),
  firecrawl_protected_api_key BLOB,
  firecrawl_enabled INTEGER NOT NULL DEFAULT 0 CHECK (firecrawl_enabled IN (0, 1)),
  firecrawl_test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (firecrawl_test_status IN ('untested', 'success', 'failed')),
  firecrawl_last_tested_at TEXT,
  firecrawl_concurrency INTEGER NOT NULL DEFAULT 5
    CHECK (firecrawl_concurrency BETWEEN 1 AND 10),
  scrape_timeout_ms INTEGER NOT NULL DEFAULT 10000
    CHECK (scrape_timeout_ms BETWEEN 1000 AND 60000),
  updated_at TEXT NOT NULL
);

INSERT INTO web_search_settings (id, updated_at)
VALUES (1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
