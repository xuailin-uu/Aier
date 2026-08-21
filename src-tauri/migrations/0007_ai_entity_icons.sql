ALTER TABLE ai_providers
ADD COLUMN icon_json TEXT CHECK (icon_json IS NULL OR json_valid(icon_json));

ALTER TABLE ai_models
ADD COLUMN icon_json TEXT CHECK (icon_json IS NULL OR json_valid(icon_json));
