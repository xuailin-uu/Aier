-- Additive HTTP call telemetry for AI usage analytics.
-- Never store API keys, authorization headers, or raw user credentials here.
CREATE TABLE ai_model_call_logs (
  id TEXT PRIMARY KEY,
  request_id TEXT,
  source TEXT NOT NULL DEFAULT 'chat'
    CHECK (source IN ('chat', 'agent', 'summary', 'title', 'translation', 'image', 'test')),
  conversation_id TEXT REFERENCES ai_chat_conversations(id) ON DELETE SET NULL,
  message_id TEXT REFERENCES ai_chat_messages(id) ON DELETE SET NULL,
  agent_task_id TEXT,
  project_group_id TEXT REFERENCES ai_chat_groups(id) ON DELETE SET NULL,
  provider_name TEXT NOT NULL DEFAULT '',
  api_format TEXT,
  model_name TEXT NOT NULL DEFAULT '',
  api_key_label TEXT,
  is_stream INTEGER NOT NULL DEFAULT 1 CHECK (is_stream IN (0, 1)),
  inbound_endpoint TEXT,
  upstream_endpoint TEXT,
  status_code INTEGER CHECK (status_code IS NULL OR (status_code >= 100 AND status_code <= 599)),
  upstream_status_code INTEGER CHECK (upstream_status_code IS NULL OR (upstream_status_code >= 100 AND upstream_status_code <= 599)),
  outcome TEXT NOT NULL DEFAULT 'completed'
    CHECK (outcome IN ('completed', 'failed', 'cancelled')),
  input_tokens INTEGER CHECK (input_tokens IS NULL OR input_tokens >= 0),
  output_tokens INTEGER CHECK (output_tokens IS NULL OR output_tokens >= 0),
  cache_creation_tokens INTEGER CHECK (cache_creation_tokens IS NULL OR cache_creation_tokens >= 0),
  cache_read_tokens INTEGER CHECK (cache_read_tokens IS NULL OR cache_read_tokens >= 0),
  first_token_ms INTEGER CHECK (first_token_ms IS NULL OR first_token_ms >= 0),
  total_duration_ms INTEGER CHECK (total_duration_ms IS NULL OR total_duration_ms >= 0),
  error_code TEXT,
  error_message TEXT,
  response_body TEXT,
  response_truncated INTEGER NOT NULL DEFAULT 0 CHECK (response_truncated IN (0, 1)),
  created_at TEXT NOT NULL
);

CREATE INDEX idx_ai_model_call_logs_created_at
  ON ai_model_call_logs(created_at DESC);
CREATE INDEX idx_ai_model_call_logs_model_created
  ON ai_model_call_logs(model_name, created_at DESC);
CREATE INDEX idx_ai_model_call_logs_status_created
  ON ai_model_call_logs(status_code, created_at DESC);
CREATE INDEX idx_ai_model_call_logs_project_created
  ON ai_model_call_logs(project_group_id, created_at DESC);
CREATE INDEX idx_ai_model_call_logs_message
  ON ai_model_call_logs(message_id) WHERE message_id IS NOT NULL;
