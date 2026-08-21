CREATE TABLE prompt_categories (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (length(trim(name)) BETWEEN 1 AND 40)
);

CREATE TABLE prompt_tags (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (length(trim(name)) BETWEEN 1 AND 32)
);

CREATE TABLE prompts (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    category_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (category_id) REFERENCES prompt_categories(id) ON DELETE SET NULL,
    CHECK (length(trim(title)) BETWEEN 1 AND 120),
    CHECK (length(content) BETWEEN 1 AND 131072)
);

CREATE TABLE prompt_tag_links (
    prompt_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (prompt_id, tag_id),
    FOREIGN KEY (prompt_id) REFERENCES prompts(id) ON DELETE CASCADE,
    FOREIGN KEY (tag_id) REFERENCES prompt_tags(id) ON DELETE CASCADE
);

CREATE INDEX idx_prompts_updated_at ON prompts(updated_at DESC);
CREATE INDEX idx_prompts_category_id ON prompts(category_id);
CREATE INDEX idx_prompt_tag_links_tag_id ON prompt_tag_links(tag_id, prompt_id);
