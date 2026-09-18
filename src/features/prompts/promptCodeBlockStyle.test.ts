/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const wangEditorSource = readFileSync(
  new URL("../quick-drafts/WangMarkdownEditor.tsx", import.meta.url),
  "utf8",
);

describe("prompt code block styles", () => {
  it("uses theme-aware selection colors", () => {
    expect(tokensCss).toContain("--selection: #cddaf5;");
    expect(tokensCss).toContain("--selection: #33466f;");
  });

  it("keeps code block copy actions lightweight without the blue capsule", () => {
    expect(appCss).toContain(".prompt-card__copy {");
    expect(appCss).toContain(".milkdown-code-block .tools-button-group > button");
    expect(appCss).toContain(".ai-markdown-code__header > .ant-actions");
    expect(appCss).toMatch(
      /\.milkdown-code-block \.tools-button-group > \.copy-button \{[\s\S]*?border-color: transparent;[\s\S]*?background: transparent;/,
    );
    expect(appCss).toMatch(
      /\.ai-markdown-code__header > \.ant-actions \{[\s\S]*?border: 1px solid transparent;[\s\S]*?background: transparent;/,
    );
    expect(appCss).not.toContain("#ddf4ff");
  });

  it("keeps XMarkdown preview code blocks on semantic theme colors", () => {
    expect(appCss).toContain(".prompt-md-preview pre:has(> .ai-markdown-code) {");
    expect(appCss).toMatch(
      /\.ai-markdown-code \{[\s\S]*?color: var\(--code-foreground\);/,
    );
    expect(appCss).toContain("background: var(--code-background);");
  });

  it("keeps the shared editor's complete toolbar, including code blocks", () => {
    expect(wangEditorSource).toContain(
      "const toolbarConfig = useMemo<Partial<IToolbarConfig>>(() => ({}), [])",
    );
    expect(wangEditorSource).not.toContain("excludeKeys");
    expect(wangEditorSource).toContain('<Toolbar');
    expect(wangEditorSource).toContain('mode="default"');
  });

  it("keeps copy feedback in preview code blocks", () => {
    expect(appCss).toContain(":has(.ant-typography-copy-success)");
    expect(appCss).toContain('content: "已复制";');
    expect(appCss).toContain("transform: scale(0.96);");
  });
});
