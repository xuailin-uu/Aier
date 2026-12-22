-- Support multiple API keys per non-OAuth model provider and bind models to specific keys.
CREATE TABLE ai_provider_api_keys (
  id TEXT PRIMARY KEY,
  provider_id TEXT NOT NULL REFERENCES ai_providers(id) ON DELETE CASCADE,
  label TEXT NOT NULL,
  protected_api_key BLOB NOT NULL,
  sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX idx_ai_provider_api_keys_provider
  ON ai_provider_api_keys (provider_id, sort_order, created_at);

-- Preserve every existing API-key provider's primary credential as its default key entry.
INSERT INTO ai_provider_api_keys (
  id, provider_id, label, protected_api_key, sort_order, created_at, updated_at
)
SELECT 'legacy-' || id, id, '默认 Key', protected_api_key, 0, created_at, updated_at
FROM ai_providers
WHERE oauth_service IS NULL;

-- Optional foreign key binding a model to one of its provider's API keys.
-- NULL falls back to the provider's primary key (or OAuth grant).
ALTER TABLE ai_models ADD COLUMN api_key_id TEXT
  REFERENCES ai_provider_api_keys(id) ON DELETE SET NULL;

-- Bind existing models of non-OAuth providers to their provider's default key.
UPDATE ai_models
SET api_key_id = (
  SELECT k.id
  FROM ai_provider_api_keys k
  WHERE k.provider_id = ai_models.provider_id
  ORDER BY k.sort_order ASC, k.created_at ASC
  LIMIT 1
)
WHERE provider_id IN (SELECT id FROM ai_providers WHERE oauth_service IS NULL);
