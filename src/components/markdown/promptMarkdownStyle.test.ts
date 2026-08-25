import { describe, expect, it } from "vitest";

import {
  normalizePromptBackgroundColor,
  normalizePromptTextColor,
  promptBackgroundColors,
  promptStyleDirectiveRenderer,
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

  it("maps a valid directive to safe preview data attributes", () => {
    const directive: {
      attributes: Record<string, string>;
      children: Array<{ type: string; value: string }>;
      data?: Record<string, unknown>;
      name: string;
      type: string;
    } = {
      type: "textDirective",
      name: "prompt-style",
      attributes: { background: "green", color: "blue" },
      children: [{ type: "text", value: "styled" }],
    };
    const tree = { type: "root", children: [directive] };

    promptStyleDirectiveRenderer()(tree);

    expect(directive.data).toEqual({
      hName: "span",
      hProperties: {
        dataPromptBackgroundColor: "green",
        dataPromptStyle: "true",
        dataPromptTextColor: "blue",
      },
    });
  });

  it("does not render unsupported directive values as styles", () => {
    const directive = {
      type: "textDirective",
      name: "prompt-style",
      attributes: { background: "url(javascript:alert(1))", color: "unknown" },
      children: [{ type: "text", value: "plain" }],
    };
    const tree = { type: "root", children: [directive] };

    promptStyleDirectiveRenderer()(tree);

    expect(directive).not.toHaveProperty("data");
  });
});
