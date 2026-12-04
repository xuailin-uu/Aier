-- Positions belong to one generation of the reply. Message sequences survive branching.
ALTER TABLE ai_chat_messages ADD COLUMN steering_positions_json TEXT NOT NULL DEFAULT '[]';
