/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appShellSource = readFileSync(
  new URL("../../components/shell/AppShell.tsx", import.meta.url),
  "utf8",
);
const fileManagerSource = readFileSync(new URL("./FileManagerPage.tsx", import.meta.url), "utf8");
const entryPaneSource = readFileSync(new URL("./FileEntryPane.tsx", import.meta.url), "utf8");
const previewPaneSource = readFileSync(new URL("./FilePreviewPane.tsx", import.meta.url), "utf8");
const textEditorSource = readFileSync(new URL("./FileTextEditor.tsx", import.meta.url), "utf8");
const sharedTextEditorSource = readFileSync(
  new URL("../../components/editors/TextCodeEditor.tsx", import.meta.url),
  "utf8",
);
const sharedTextEditorStyles = readFileSync(
  new URL("../../components/editors/text-code-editor.css", import.meta.url),
  "utf8",
);
const fileManagerStyles = readFileSync(new URL("./file-manager.css", import.meta.url), "utf8");

describe("file manager layout integration", () => {
  it("renders search results inside the left current-directory pane", () => {
    const columnsStart = fileManagerSource.indexOf('<section className="file-manager-columns">');
    const searchPaneStart = fileManagerSource.indexOf(
      '<section className="file-entry-pane file-entry-pane--search"',
      columnsStart,
    );
    const searchResultsStart = fileManagerSource.indexOf("<FileSearchResults", searchPaneStart);

    expect(columnsStart).toBeGreaterThan(-1);
    expect(searchPaneStart).toBeGreaterThan(columnsStart);
    expect(searchResultsStart).toBeGreaterThan(searchPaneStart);
  });

  it("uses the global status bar slots without a route-label placeholder", () => {
    expect(appShellSource).toContain('id="bottom-status-bar-left-slot"');
    expect(appShellSource).toContain('id="bottom-status-bar-right-slot"');
    expect(appShellSource).not.toContain("bottom-status-bar__route");
    expect(fileManagerSource).toContain("createPortal(");
    expect(fileManagerSource).not.toContain('className="file-manager-statusbar"');
  });

  it("keeps type and size columns aligned while folder names take the remaining width", () => {
    expect(entryPaneSource).toContain("data-directory={entry.isDirectory || undefined}");
    expect(entryPaneSource).toContain('entry.isDirectory ? "文件夹" : "文件"');
    expect(entryPaneSource).toContain('className="file-list-item__size"');
    expect(fileManagerStyles).toMatch(
      /\.file-list-item\s*\{[\s\S]*?grid-template-columns:\s*1\.25rem minmax\(0, 1fr\) 7\.75rem 3rem 4\.25rem;/,
    );
  });

  it("supports inline editing, search and replace, contextual clipboard actions, and save", () => {
    expect(previewPaneSource).toContain("<FileTextEditor");
    expect(textEditorSource).toContain("<TextCodeEditor");
    expect(sharedTextEditorSource).toContain("openSearchPanel(view)");
    expect(textEditorSource).toContain("commands.saveTextFile");
    expect(sharedTextEditorSource).toContain("<ContextMenuItem disabled={!hasSelection}");
    expect(sharedTextEditorSource).toContain("LanguageDescription.matchFilename");
    expect(sharedTextEditorSource).toContain("syntaxHighlighting(editorHighlightStyle)");
    expect(textEditorSource).not.toContain("MarkdownPreview");
    expect(textEditorSource).not.toContain("高亮预览");
    expect(textEditorSource).toContain("保存");
  });

  it("keeps the always-editable highlighted code surface edge-to-edge", () => {
    expect(fileManagerStyles).toMatch(
      /\.file-text-editor__surface\s*\{[\s\S]*?padding:\s*0;/,
    );
    expect(fileManagerStyles).toMatch(
      /\.file-text-editor__codemirror\s*\{[\s\S]*?border-radius:\s*0;/,
    );
  });

  it("keeps the search and replace panel compact and exposes the required navigation", () => {
    expect(sharedTextEditorSource).toContain('Find: "搜索"');
    expect(sharedTextEditorSource).toContain('previous: "上一个"');
    expect(sharedTextEditorSource).toContain('next: "下一个"');
    expect(sharedTextEditorStyles).toContain('button[name="replaceAll"]');
    expect(sharedTextEditorStyles).toContain('button[name="prev"]');
    expect(sharedTextEditorStyles).toContain('button[name="next"]');
  });
});
