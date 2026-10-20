/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const editorSource = readFileSync(new URL("./PromptEditorPage.tsx", import.meta.url), "utf8");
const preloadSource = readFileSync(new URL("./prompt-preload.ts", import.meta.url), "utf8");
const wangEditorSource = readFileSync(
  new URL("../quick-drafts/WangMarkdownEditor.tsx", import.meta.url),
  "utf8",
);
const wangEditorStyles = readFileSync(
  new URL("../quick-drafts/wang-markdown-editor.css", import.meta.url),
  "utf8",
);
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("prompt editor layout", () => {
  it("keeps the preview tab independently scrollable", () => {
    expect(editorSource).toContain(
      '<Tabs.Content className="prompt-editor-page__preview-panel" value="preview">',
    );
    expect(appCss).toMatch(
      /\.prompt-editor-page__workspace \[role="tabpanel"\]\.prompt-editor-page__preview-panel\s*\{[^}]*overflow-x: hidden;[^}]*overflow-y: auto;[^}]*overscroll-behavior: contain;/s,
    );
  });

  it("uses a compact accessible back icon without descriptive copy", () => {
    expect(editorSource).toContain('aria-label="返回提示词列表"');
    expect(editorSource).toContain("<ChevronLeft");
    expect(editorSource).not.toContain("使用 Milkdown 编写并预览 Markdown 内容");
    expect(editorSource).not.toContain("button button--secondary prompt-editor-page__back");
  });

  it("reuses the wangEditor component with its responsive outline", () => {
    expect(editorSource).toContain("<WangMarkdownEditor");
    expect(editorSource).not.toContain("<PromptMarkdownEditor");
    expect(editorSource).toContain('className="prompt-wang-markdown-editor"');
    expect(editorSource).toContain("maxLength={promptContentMaxLength}");
    expect(preloadSource).toContain('import("../quick-drafts/markdown-editor")');
    expect(wangEditorSource).toContain("tocbot.init({");
    expect(wangEditorSource).toContain('headingSelector: "h1, h2, h3, h4, h5"');
    expect(wangEditorStyles).toContain(
      "grid-template-columns: minmax(0, 1fr) clamp(10rem, 17vw, 14rem)",
    );
    expect(appCss).toMatch(
      /\.prompt-wang-markdown-editor\s*\{[^}]*min-height: 18rem;[^}]*border: 1px solid var\(--border\);/s,
    );
    expect(wangEditorSource).toMatch(/<Toolbar[\s\S]*?\/>\s*<Editor/);
    expect(wangEditorStyles).toContain(".quick-draft-wang-editor.w-e-full-screen-container");
  });

  it("flushes pending rich text before button and keyboard saves", () => {
    expect(editorSource).toContain("markdownEditorRef.current?.flush() ?? value.content");
    expect(editorSource).toContain("await onSubmit(nextValue)");
    expect(editorSource).toContain("onSave={() => formRef.current?.requestSubmit()}");
    expect(wangEditorSource).toContain('event.key.toLowerCase() !== "s"');
    expect(wangEditorSource).toContain("onSaveRef.current?.()");
  });

  it("keeps outline clicks fixed while content scrolling follows the active heading", () => {
    expect(wangEditorSource).toContain("disableTocScrollSync: true");
    expect(wangEditorSource).toContain(
      "outlineSyncSuppressedUntil = performance.now() + outlineClickScrollSuppression",
    );
    expect(wangEditorSource).toContain(
      'scrollContainer.addEventListener("scroll", editorScrollHandler',
    );
    expect(wangEditorSource).toContain("centerActiveOutlineLink");
  });
});
