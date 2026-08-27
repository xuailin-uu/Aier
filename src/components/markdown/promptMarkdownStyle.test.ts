import { describe, expect, it } from "vitest";

import {
  normalizePromptBackgroundColor,
  normalizePromptTextColor,
  promptBackgroundColors,
  promptStyleXMarkdownExtensions,
  promptTextColors,
} from "./promptMarkdownStyle";

describe("prompt Markdown styles", () => {
  it("accepts only colors from the built-in palettes", () => {
    expect(normalizePromptTextColor("blue")).toBe("blue");
    expect(normalizePromptTextColor("expression(alert())")).toBeNull();
    expect(normalizePromptBackgroundColor("green")).toBe("green");
    expect(normalizePromptBackgroundColor("#62d256")).toBeNull();
    expect(promptTextColors).toHaveLength(8);
    expect(promptBackgroundColors).toHaveLength(16);
  });

  it("registers the prompt style syntax as an inline XMarkdown extension", () => {
    expect(promptStyleXMarkdownExtensions).toHaveLength(1);
    expect(promptStyleXMarkdownExtensions[0]).toMatchObject({
      level: "inline",
      name: "promptStyle",
    });
  });
});
