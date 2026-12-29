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
const sharedSearchSource = readFileSync(
  new URL("../../components/editors/editor-search.tsx", import.meta.url),
  "utf8",
);
const sharedTextEditorStyles = readFileSync(
  new URL("../../components/editors/editor-search.css", import.meta.url),
  "utf8",
);
const fileManagerStyles = readFileSync(new URL("./file-manager.css", import.meta.url), "utf8");

describe("file manager layout integration", () => {
  it("keeps search in the right workspace alongside the protected directory view", () => {
    const columnsStart = fileManagerSource.indexOf('className="file-manager-columns"');
    const searchPaneStart = fileManagerSource.indexOf(
      '<section className="file-entry-pane file-entry-pane--search"',
      columnsStart,
    );
    const searchResultsStart = fileManagerSource.indexOf("<FileSearchResults", searchPaneStart);

    expect(columnsStart).toBeGreaterThan(-1);
    const sidebar = fileManagerSource.indexOf("<FileSidebar", columnsStart);
    const content = fileManagerSource.indexOf('id="file-manager-content"', sidebar);
    expect(sidebar).toBeGreaterThan(columnsStart);
    expect(content).toBeGreaterThan(sidebar);
    expect(searchPaneStart).toBeGreaterThan(content);
    expect(searchResultsStart).toBeGreaterThan(searchPaneStart);
  });

  it("places the index under the drive list and keeps the global slots free", () => {
    expect(appShellSource).toContain('id="bottom-status-bar-left-slot"');
    expect(appShellSource).toContain('id="bottom-status-bar-right-slot"');
    expect(appShellSource).not.toContain("bottom-status-bar__route");
    expect(fileManagerSource).not.toContain("useStatusBarTargets");
    expect(fileManagerSource).not.toContain("createPortal(");
    expect(fileManagerSource).toMatch(/<FileSidebar[^>]*>\s*<FileIndexPanel[\s\S]*?<\/FileSidebar>/);
    const locations = readFileSync(new URL("./FileLocations.tsx", import.meta.url), "utf8");
    expect(locations).toMatch(/此电脑[\s\S]*?roots\.map[\s\S]*?\{props.children\}\s*<\/nav>/);
    expect(fileManagerSource).not.toContain('className="file-manager-statusbar"');
  });

  it("hosts view controls in the breadcrumb toolbar and supports nested list expansion", () => {
    expect(fileManagerSource).not.toContain("statusBarTargets.right");
    expect(fileManagerSource.indexOf("<FileViewControls")).toBeGreaterThan(fileManagerSource.indexOf("</PathBreadcrumbs>"));
    expect(entryPaneSource).toContain('aria-expanded={open}');
    expect(entryPaneSource).toContain('role={tree ? "treeitem" : "option"}');
    expect(entryPaneSource).not.toContain("file-entry-sort");
  });

  it("keeps type and size columns aligned while folder names take the remaining width", () => {
    expect(entryPaneSource).toContain("data-directory={entry.isDirectory || undefined}");
    expect(entryPaneSource).toContain('fileTypeLabel(entry, details?.typeName)');
    expect(entryPaneSource).toContain('className="file-list-item__size"');
    expect(fileManagerStyles).toMatch(
      /\.file-list-item\s*\{[\s\S]*?grid-template-columns:\s*1\.25rem minmax\(0, 1fr\) 6\.75rem 7rem 5rem;/,
    );
  });

  it("supports inline editing, search and replace, contextual clipboard actions, and save", () => {
    expect(previewPaneSource).toContain("<FileTextEditor");
    expect(textEditorSource).toContain("<TextCodeEditor");
    expect(sharedTextEditorSource).toContain("toggleEditorSearch(view)");
    expect(textEditorSource).toContain("commands.saveTextFile");
    expect(sharedTextEditorSource).toContain("<ContextMenuItem disabled={!hasSelection}");
    expect(sharedTextEditorSource).toContain("fileSyntax(fileName)");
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
    expect(sharedSearchSource).toContain('button("prev", "上一个（Shift+Enter）", ArrowUp)');
    expect(sharedSearchSource).toContain('button("next", "下一个（Enter）", ArrowDown)');
    expect(sharedSearchSource).toContain('button("replaceAll", "全部替换", ReplaceAll)');
    expect(sharedSearchSource).toContain("replaceField.hidden = replacements.hidden = true");
    expect(sharedTextEditorStyles).toContain('button[name="expand"][aria-expanded="true"]');
    expect(sharedTextEditorStyles).toContain(".cm-search [hidden] { display: none; }");
  });
});
