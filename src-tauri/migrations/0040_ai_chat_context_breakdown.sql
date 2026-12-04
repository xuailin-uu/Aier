ALTER TABLE ai_chat_messages ADD COLUMN context_breakdown_json TEXT
    CHECK (context_breakdown_json IS NULL OR
           (length(context_breakdown_json) <= 512 AND json_valid(context_breakdown_json)));
