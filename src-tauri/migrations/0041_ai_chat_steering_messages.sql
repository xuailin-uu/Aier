ALTER TABLE ai_chat_messages ADD COLUMN is_steering INTEGER NOT NULL DEFAULT 0
    CHECK (is_steering IN (0, 1) AND (is_steering = 0 OR role = 'user'));

-- Existing turns record the original prompt and reply IDs. Only accepted steering
-- was inserted between that pair; an ordinary queued send created its own pair.
UPDATE ai_chat_messages SET is_steering = 1 WHERE id IN (
    SELECT m.id FROM ai_agent_runs r
    JOIN ai_chat_messages u ON u.id = r.user_id AND u.conversation_id = r.thread_id
    JOIN ai_chat_messages a ON a.id = r.assistant_id AND a.conversation_id = r.thread_id
    JOIN ai_chat_messages m ON m.conversation_id = r.thread_id
        AND m.sequence > u.sequence AND m.sequence < a.sequence AND m.role = 'user'
);
