CREATE TABLE ai_providers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL COLLATE NOCASE UNIQUE,
  base_url TEXT NOT NULL,
  api_format TEXT NOT NULL CHECK (api_format IN ('chatCompletions', 'responses')),
  protected_api_key BLOB NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE ai_models (
  id TEXT PRIMARY KEY,
  provider_id TEXT NOT NULL REFERENCES ai_providers(id) ON DELETE CASCADE,
  model_id TEXT NOT NULL,
  display_name TEXT NOT NULL,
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

CREATE INDEX idx_ai_models_scope_order
  ON ai_models (default_scope, sort_order, created_at);
CREATE INDEX idx_ai_models_provider
  ON ai_models (provider_id, sort_order);
CREATE UNIQUE INDEX idx_ai_models_default_scope
  ON ai_models (default_scope) WHERE is_default = 1;
