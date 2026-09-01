ALTER TABLE ai_chat_messages
ADD COLUMN web_search_json TEXT
CHECK (web_search_json IS NULL OR json_valid(web_search_json));
