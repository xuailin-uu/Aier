CREATE TABLE translation_providers (
  provider TEXT PRIMARY KEY CHECK (provider IN ('tencent', 'baidu', 'youdao', 'aliyun')),
  protected_credentials BLOB,
  enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  test_status TEXT NOT NULL DEFAULT 'untested'
    CHECK (test_status IN (
      'untested', 'success', 'authenticationFailed', 'quotaExceeded',
      'timeout', 'unsupportedLanguage', 'unavailable'
    )),
  last_tested_at TEXT,
  last_test_latency_ms INTEGER CHECK (last_test_latency_ms IS NULL OR last_test_latency_ms >= 0),
  last_test_error TEXT,
  updated_at TEXT NOT NULL
);

INSERT INTO translation_providers (provider, updated_at) VALUES
  ('tencent', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  ('baidu', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  ('youdao', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  ('aliyun', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE translation_settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  default_provider TEXT REFERENCES translation_providers(provider),
  default_target_language TEXT NOT NULL DEFAULT 'zh-Hans',
  request_timeout_ms INTEGER NOT NULL DEFAULT 10000
    CHECK (request_timeout_ms BETWEEN 1000 AND 60000),
  auto_detect_source INTEGER NOT NULL DEFAULT 1 CHECK (auto_detect_source IN (0, 1)),
  fallback_enabled INTEGER NOT NULL DEFAULT 1 CHECK (fallback_enabled IN (0, 1)),
  updated_at TEXT NOT NULL
);

INSERT INTO translation_settings (id, updated_at)
VALUES (1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
