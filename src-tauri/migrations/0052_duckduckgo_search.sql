CREATE TABLE web_search_providers_new (
  provider TEXT PRIMARY KEY CHECK (provider IN ('tavily', 'serpApi', 'exa', 'duckDuckGo')),
  protected_api_key BLOB,
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (test_status IN ('untested', 'success', 'failed')),
  last_tested_at TEXT,
  updated_at TEXT NOT NULL,
  CHECK (provider <> 'duckDuckGo' OR protected_api_key IS NULL)
);

INSERT INTO web_search_providers_new (
  provider, protected_api_key, enabled, test_status, last_tested_at, updated_at
)
SELECT provider, protected_api_key, enabled, test_status, last_tested_at, updated_at
FROM web_search_providers;

INSERT INTO web_search_providers_new (provider, updated_at)
VALUES ('duckDuckGo', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

ALTER TABLE web_search_settings RENAME TO web_search_settings_backup;
ALTER TABLE web_search_providers RENAME TO web_search_providers_backup;
ALTER TABLE web_search_providers_new RENAME TO web_search_providers;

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

INSERT INTO web_search_settings (
  id, default_provider, result_limit, search_timeout_ms, max_sources_for_llm,
  firecrawl_protected_api_key, firecrawl_enabled, firecrawl_test_status,
  firecrawl_last_tested_at, firecrawl_concurrency, scrape_timeout_ms, updated_at
)
SELECT id, default_provider, result_limit, search_timeout_ms, max_sources_for_llm,
  firecrawl_protected_api_key, firecrawl_enabled, firecrawl_test_status,
  firecrawl_last_tested_at, firecrawl_concurrency, scrape_timeout_ms, updated_at
FROM web_search_settings_backup;

DROP TABLE web_search_settings_backup;
DROP TABLE web_search_providers_backup;
