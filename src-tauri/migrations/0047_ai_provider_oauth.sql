-- Existing credentials stay protected with the current user's DataProtector.
ALTER TABLE ai_providers ADD COLUMN oauth_service TEXT
  CHECK (oauth_service IN ('codex','claude','antigravity','xai','openrouter'));
ALTER TABLE ai_providers ADD COLUMN model_prefix TEXT;
CREATE UNIQUE INDEX ai_oauth_route ON ai_providers(base_url, model_prefix)
  WHERE model_prefix IS NOT NULL;
