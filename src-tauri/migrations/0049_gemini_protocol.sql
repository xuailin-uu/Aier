-- SQLite cannot alter a CHECK constraint in place. Rebuild the two related
-- tables while keeping the provider/model records and their indexes intact.
CREATE TABLE ai_providers_new (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL COLLATE NOCASE UNIQUE,
  base_url TEXT NOT NULL,
  api_format TEXT NOT NULL CHECK (api_format IN ('chatCompletions', 'responses', 'anthropicMessages', 'gemini')),
  protected_api_key BLOB NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  icon_json TEXT CHECK (icon_json IS NULL OR json_valid(icon_json)),
  oauth_service TEXT CHECK (oauth_service IN ('codex','claude','antigravity','xai','openrouter')),
  model_prefix TEXT
);

INSERT INTO ai_providers_new (
  id, name, base_url, api_format, protected_api_key, created_at, updated_at, icon_json, oauth_service, model_prefix
)
SELECT id, name, base_url, api_format, protected_api_key, created_at, updated_at, icon_json, oauth_service, model_prefix
FROM ai_providers;

CREATE TABLE ai_models_backup AS
SELECT id, provider_id, model_id, display_name, icon_json, category, default_scope,
       sort_order, is_default, config_json, created_at, updated_at
FROM ai_models;

DROP TABLE ai_models;
DROP TABLE ai_providers;

ALTER TABLE ai_providers_new RENAME TO ai_providers;

CREATE TABLE ai_models (
  id TEXT PRIMARY KEY,
  provider_id TEXT NOT NULL REFERENCES ai_providers(id) ON DELETE CASCADE,
  model_id TEXT NOT NULL,
  display_name TEXT NOT NULL,
  icon_json TEXT CHECK (icon_json IS NULL OR json_valid(icon_json)),
  category TEXT NOT NULL CHECK (
    category IN ('text', 'image', 'multimodal', 'embedding', 'reranker')
  ),
  default_scope TEXT NOT NULL CHECK (
    default_scope IN ('chat', 'imageGeneration', 'embedding', 'rerank')
  ),
  sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
  is_default INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
  config_json TEXT NOT NULL CHECK (json_valid(config_json)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (provider_id, model_id)
);

INSERT INTO ai_models (
  id, provider_id, model_id, display_name, icon_json, category, default_scope,
  sort_order, is_default, config_json, created_at, updated_at
)
SELECT id, provider_id, model_id, display_name, icon_json, category, default_scope,
       sort_order, is_default, config_json, created_at, updated_at
FROM ai_models_backup;

DROP TABLE ai_models_backup;

CREATE INDEX idx_ai_models_scope_order
  ON ai_models (default_scope, sort_order, created_at);
CREATE INDEX idx_ai_models_provider
  ON ai_models (provider_id, sort_order);
CREATE UNIQUE INDEX idx_ai_models_default_scope
  ON ai_models (default_scope) WHERE is_default = 1;

CREATE UNIQUE INDEX ai_oauth_route ON ai_providers(base_url, model_prefix) WHERE model_prefix IS NOT NULL;
