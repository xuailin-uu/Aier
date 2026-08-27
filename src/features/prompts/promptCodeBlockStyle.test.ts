/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const promptMarkdownSource = readFileSync(new URL("./PromptMarkdown.tsx", import.meta.url), "utf8");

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

  it("prevents gutter selection and hides automatic selection matches", () => {
    expect(appCss).toMatch(/\.milkdown-code-block \.cm-gutters \{[\s\S]*?user-select: none;/);
    expect(appCss).toMatch(/\.milkdown-code-block \.cm-gutterElement \{[\s\S]*?user-select: none;/);
    expect(appCss).toContain(".milkdown-code-block .cm-selectionMatch");
    expect(appCss).toContain("background: transparent !important;");
  });

  it("uses equal vertical spacing around the language selector", () => {
    expect(appCss).toMatch(/\.milkdown-code-block \.tools \{[\s\S]*?padding: var\(--space-1\) var\(--space-2\);/);
    expect(appCss).toMatch(/\.milkdown-code-block \.language-picker \{[\s\S]*?padding-block: var\(--space-1\);/);
  });

  it("places the language control first without a decorative code block label", () => {
    expect(appCss).toContain(".milkdown-code-block .tools::before");
    expect(appCss).toContain("content: none;");
    expect(appCss).toContain(".milkdown-code-block .language-button {");
    expect(appCss).toContain("margin-right: auto;");
    expect(appCss).not.toContain('content: "▾  代码块";');
  });

  it("matches prompt copy feedback in editor and preview code blocks", () => {
    expect(promptMarkdownSource).toContain("copyIcon: promptCodeCopyIcon");
    expect(promptMarkdownSource).toContain("onCopy: showCodeCopySuccess");
    expect(promptMarkdownSource).toContain('data-prompt-code-copy-icon="done"');
    expect(appCss).toContain('.copy-button[data-copy-state="done"]');
    expect(appCss).toContain(":has(.ant-typography-copy-success)");
    expect(appCss).toContain('content: "已复制";');
    expect(appCss).toContain("transform: scale(0.96);");
  });
});
