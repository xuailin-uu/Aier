/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const promptEditorSource = readFileSync(new URL("./PromptEditorPage.tsx", import.meta.url), "utf8");
const wangEditorSource = readFileSync(
  new URL("../quick-drafts/WangMarkdownEditor.tsx", import.meta.url),
  "utf8",
);
const markdownSource = readFileSync(
  new URL("../quick-drafts/wang-markdown.ts", import.meta.url),
  "utf8",
);

describe("prompt style menu presentation", () => {
  it("uses the same full wangEditor toolbar as quick drafts", () => {
    expect(promptEditorSource).toContain("<WangMarkdownEditor");
    expect(wangEditorSource).toContain(
      "const toolbarConfig = useMemo<Partial<IToolbarConfig>>(() => ({}), [])",
    );
    expect(wangEditorSource).not.toContain("excludeKeys");
  });

  it("preserves font and color styles while converting back to Markdown", () => {
    expect(markdownSource).toContain('"background-color"');
    expect(markdownSource).toContain('"color"');
    expect(markdownSource).toContain('"font-family"');
    expect(markdownSource).toContain('"font-size"');
    expect(markdownSource).toContain('turndown.keep(["span", "video", "source"])');
  });
});
