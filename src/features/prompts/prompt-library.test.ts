import { describe, expect, it } from "vitest";

import type { PromptEntry } from "../../lib/ipc/bindings";
import {
  filterPrompts,
  promptContentExcerpt,
  promptPaginationItems,
} from "./prompt-library";

const prompt: PromptEntry = {
  id: "prompt-1",
  title: "代码审查",
  content: "# Role\nReview Rust code for safety.",
  category: {
    id: "category-dev",
    name: "开发",
    createdAt: "2026-01-01",
    updatedAt: "2026-01-01",
  },
  tags: [
    {
      id: "tag-rust",
      name: "Rust",
      createdAt: "2026-01-01",
      updatedAt: "2026-01-01",
    },
  ],
  createdAt: "2026-01-01",
  updatedAt: "2026-01-01",
};

describe("filterPrompts", () => {
  it("searches title, markdown content, category and tags", () => {
    for (const query of ["代码", "safety", "开发", "rust"]) {
      expect(filterPrompts([prompt], { query, categoryId: "", tagId: "" })).toEqual([prompt]);
    }
    expect(filterPrompts([prompt], { query: "营销", categoryId: "", tagId: "" })).toEqual([]);
  });

  it("combines category and tag filters", () => {
    expect(
      filterPrompts([prompt], {
        query: "",
        categoryId: "category-dev",
        tagId: "tag-rust",
      }),
    ).toEqual([prompt]);
    expect(
      filterPrompts([prompt], {
        query: "",
        categoryId: "category-other",
        tagId: "tag-rust",
      }),
    ).toEqual([]);
  });

  it("preserves the persisted library order while filtering", () => {
    const secondPrompt = {
      ...prompt,
      id: "prompt-2",
      title: "第二条",
    };
    expect(
      filterPrompts([secondPrompt, prompt], { query: "", categoryId: "", tagId: "" })
        .map((item) => item.id),
    ).toEqual(["prompt-2", "prompt-1"]);
  });
});

describe("promptContentExcerpt", () => {
  it("normalizes line endings and truncates bounded previews", () => {
    expect(promptContentExcerpt("a\r\nb", 20)).toBe("a\nb");
    expect(promptContentExcerpt("abcdefgh", 5)).toBe("abcde…");
  });
});

describe("promptPaginationItems", () => {
  it("keeps short pagination complete", () => {
    expect(promptPaginationItems(2, 5)).toEqual([0, 1, 2, 3, 4]);
  });

  it("keeps the current page and both boundaries for long pagination", () => {
    expect(promptPaginationItems(8, 20)).toEqual([
      0,
      "start-ellipsis",
      7,
      8,
      9,
      "end-ellipsis",
      19,
    ]);
  });
});
