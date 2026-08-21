ALTER TABLE prompts
ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0);

WITH ordered_prompts AS (
    SELECT
        id,
        ROW_NUMBER() OVER (ORDER BY updated_at DESC, created_at DESC, id ASC) - 1 AS position
    FROM prompts
)
UPDATE prompts
SET sort_order = (
    SELECT position
    FROM ordered_prompts
    WHERE ordered_prompts.id = prompts.id
);

CREATE INDEX idx_prompts_sort_order ON prompts(sort_order ASC, id ASC);
