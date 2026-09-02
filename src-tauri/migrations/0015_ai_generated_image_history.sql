ALTER TABLE ai_chat_attachments
  ADD COLUMN generation_quality TEXT
    CHECK (generation_quality IS NULL OR generation_quality IN ('auto', 'low', 'medium', 'high'));

CREATE INDEX idx_ai_chat_generated_images
  ON ai_chat_attachments(state, kind, created_at DESC, id DESC, media_type, generation_quality);
