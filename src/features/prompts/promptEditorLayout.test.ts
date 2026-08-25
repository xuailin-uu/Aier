/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const editorSource = readFileSync(new URL("./PromptEditorPage.tsx", import.meta.url), "utf8");
const blockDragSource = readFileSync(new URL("./promptBlockDrag.ts", import.meta.url), "utf8");
const markdownSource = readFileSync(new URL("./PromptMarkdown.tsx", import.meta.url), "utf8");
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
    expect(editorSource).toContain("<ArrowLeft");
    expect(editorSource).not.toContain("使用 Milkdown 编写并预览 Markdown 内容");
    expect(editorSource).not.toContain("button button--secondary prompt-editor-page__back");
  });

  it("opens the outline without narrowing or wrapping the desktop toolbar", () => {
    expect(appCss).toMatch(
      /\.prompt-markdown-outline\s*\{[^}]*position: absolute;[^}]*width: 15rem;/s,
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar\s*\{[^}]*height: var\(--prompt-editor-toolbar-height\);[^}]*flex-wrap: nowrap;/s,
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar\s*\{[^}]*overflow-x: auto;[^}]*overflow-y: hidden;/s,
    );
    expect(appCss).toContain("--prompt-editor-toolbar-scrollbar-size: var(--space-1)");
    expect(appCss).toContain(
      "--prompt-editor-toolbar-height: calc(2.75rem + var(--prompt-editor-toolbar-scrollbar-size))",
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar::\-webkit-scrollbar\s*\{[^}]*height: var\(--prompt-editor-toolbar-scrollbar-size\);/s,
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar::\-webkit-scrollbar-thumb\s*\{[^}]*background: color-mix\(in srgb, var\(--muted-foreground\) 28%, transparent\);[^}]*background-clip: content-box;/s,
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar \.top-bar-inner\s*\{[^}]*min-width: max-content;[^}]*flex-wrap: nowrap;/s,
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar:has\(\.top-bar-heading-dropdown\)\s*\{[^}]*overflow: visible;/s,
    );
    expect(appCss).toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar \.top-bar-heading-dropdown\s*\{[^}]*z-index: var\(--z-popover\);/s,
    );
    expect(appCss).not.toMatch(
      /\.prompt-milkdown-editor \.milkdown-top-bar(?: \.top-bar-inner)?\s*\{[^}]*flex-wrap: wrap;/s,
    );
    expect(appCss).toMatch(
      /\.prompt-markdown-workspace\[data-outline-collapsed="false"\][^{]*\.ProseMirror\s*\{[^}]*padding-right: calc\(15rem \+ var\(--space-8\)\);/s,
    );
  });

  it("binds outline tracking to nested editor scrolling and layout changes", () => {
    expect(markdownSource).toContain(
      'root.addEventListener("scroll", scheduleOutlineScrollSync, { capture: true, passive: true })',
    );
    expect(markdownSource).toContain("new ResizeObserver(scheduleOutlineScrollSync)");
    expect(markdownSource).toContain("syncOutlineFromScrollRef.current()");
  });

  it("bridges pointer dragging into Milkdown's complete drag event chain", () => {
    expect(markdownSource).toContain("ctx.get(block.blockServiceInstance.key)");
    expect(markdownSource).toContain("service.removeEvent(handle)");
    expect(markdownSource).toContain("handle.draggable = false");
    expect(markdownSource).toContain("dragControl.draggable = false");
    expect(markdownSource).toContain("service.addEvent(dragControl)");
    expect(markdownSource).toContain("bindPointerDragBridge");
    expect(blockDragSource).toContain('createDragEvent("dragstart"');
    expect(blockDragSource).toContain('createDragEvent("dragover"');
    expect(blockDragSource).toContain('createDragEvent("drop"');
    expect(blockDragSource).toContain("if (!isDragging())");
    expect(markdownSource).toContain("blockHandleObserver = new MutationObserver");
  });
});
