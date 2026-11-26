ALTER TABLE ai_chat_messages ADD COLUMN retained_context_tokens INTEGER
    CHECK (retained_context_tokens >= 0);
