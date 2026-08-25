import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./QuickDraftPage.tsx", import.meta.url), "utf8");
const textEditorSource = readFileSync(
  new URL("../../components/editors/TextCodeEditor.tsx", import.meta.url),
  "utf8",
);
const pageStyles = readFileSync(new URL("./quick-drafts.css", import.meta.url), "utf8");
const textEditorStyles = readFileSync(
  new URL("../../components/editors/text-code-editor.css", import.meta.url),
  "utf8",
);
const markdownMenuSource = readFileSync(
  new URL("./MarkdownContextMenu.tsx", import.meta.url),
  "utf8",
);

describe("quick draft integration", () => {
  it("routes Markdown drafts to Milkdown and other drafts to the shared text editor", () => {
    expect(pageSource).toContain("<TextCodeEditor");
    expect(pageSource).toContain("<PromptMarkdownEditor");
    expect(pageSource).toContain("isMarkdownDraft(activeDraft.name)");
    expect(pageSource).not.toContain("<MarkdownFindBar");
  });

  it("publishes recovery and editor metrics to both global status slots", () => {
    expect(pageSource).toContain('getElementById("bottom-status-bar-left-slot")');
    expect(pageSource).toContain('getElementById("bottom-status-bar-right-slot")');
    expect(pageSource).toContain("quickDraftLineEndingLabel");
    expect(pageSource).toContain("quickDraftEncodingLabel");
  });

  it("keeps text editing, search, replace, context actions and save in the shared editor", () => {
    expect(pageSource).toContain("<TextCodeEditor");
    expect(textEditorSource).toContain("openSearchPanel(view)");
    expect(textEditorSource).toContain('Find: "搜索"');
    expect(textEditorSource).toContain('"replace all": "全部替换"');
    expect(textEditorSource).toContain("<ContextMenuItem");
    expect(textEditorSource).toContain("<Trash2 size={14} /> 删除所选文本");
    expect(markdownMenuSource).toContain("<Trash2 size={14} /> 删除所选文本");
    expect(markdownMenuSource).toContain('run("delete")');
    expect(textEditorSource).toContain('key: "Mod-s"');
  });

  it("supports gutter-aligned Ctrl-wheel zoom and visible partial selection in CodeMirror", () => {
    expect(textEditorSource).toContain("EditorView.domEventHandlers");
    expect(textEditorSource).toContain("if (!event.ctrlKey || event.deltaY === 0) return false");
    expect(textEditorSource).toContain("MIN_EDITOR_FONT_SIZE = 9");
    expect(textEditorSource).toContain("MAX_EDITOR_FONT_SIZE = 24");
    expect(textEditorSource).toContain("fontSizeCompartment.reconfigure");
    expect(textEditorSource).not.toContain('style.setProperty(\n                  "--text-code-editor-font-size"');
    expect(textEditorSource).toContain("view.requestMeasure()");
    expect(textEditorStyles).toContain(".cm-editor:not(.cm-focused)");
    expect(textEditorStyles).toContain(".cm-content *::selection");
    expect(textEditorStyles).toContain("background-color: var(--selection) !important");
  });

  it("does not expose a separate save-as action or a fixed draft count", () => {
    expect(pageSource).not.toContain("另存为");
    expect(pageSource).not.toContain("/200 个草稿");
    expect(pageSource).not.toContain("个草稿 · 自动恢复开启");
    expect(pageSource).not.toContain("quickDraftFileStateLabel");
    expect(pageSource).not.toContain("{fileState &&");
  });

  it("offers TXT and Markdown creation through the shared dropdown menu", () => {
    expect(pageSource).toContain("<DropdownMenu");
    expect(pageSource).toContain('<DropdownMenuContent align="end">');
    expect(pageSource).toContain('<DropdownMenuContent align="center">');
    expect(pageSource).toContain('createDraft("txt")');
    expect(pageSource).toContain('createDraft("md")');
    expect(pageSource).not.toContain('<DropdownMenuContent className=');
  });

  it("renders a three-column file table with shared row context actions", () => {
    expect(pageSource).toContain('<span role="columnheader">文件名</span>');
    expect(pageSource).toContain('<span role="columnheader">扩展名</span>');
    expect(pageSource).toContain('<span role="columnheader">路径</span>');
    expect(pageSource).toContain("<ContextMenuContent>");
    expect(pageSource).toContain("<Save size={14} /> 保存文件");
    expect(pageSource).toContain("<Pencil size={14} /> 重命名");
    expect(pageSource).toContain("<Trash2 size={14} /> 删除草稿");
    expect(pageSource).not.toContain('<ContextMenuContent className=');
    expect(markdownMenuSource).toContain("<ContextMenuContent>");
    expect(markdownMenuSource).not.toContain('<ContextMenuContent className=');
    expect(pageStyles).not.toContain(".quick-draft-menu");
    expect(pageSource).not.toContain("quick-draft-row__delete");
    expect(pageSource).not.toContain('title="打开文件"');
    expect(pageSource).not.toContain("仅自动恢复");
  });

  it("keeps the canvas monochrome while exposing blue selection and reusable focus states", () => {
    expect(pageStyles).toContain("--primary: var(--foreground)");
    expect(pageStyles).toContain("--terminal-cursor: var(--foreground)");
    expect(pageStyles).toContain("var(--decorative-blue) 38%");
    expect(pageStyles).toContain(".quick-draft-markdown .milkdown .ProseMirror *::selection");
    expect(pageStyles).toContain("background-color: var(--selection) !important");
    expect(pageStyles).toContain("border-radius: var(--radius-sm)");
    expect(textEditorStyles).toContain(".cm-selectionBackground");
    expect(textEditorStyles).toContain("border-color: var(--ring)");
    expect(pageStyles).toContain("border-radius: 0");
    expect(pageStyles).not.toMatch(/#[0-9a-f]{3,8}/i);
  });

  it("uses a larger borderless file table with a high-contrast active row", () => {
    expect(pageStyles).toContain("font-size: var(--text-sm)");
    expect(pageStyles).toContain(".quick-draft-row.is-active");
    expect(pageStyles).toContain("background: var(--table-row-selected)");
    expect(pageStyles).toContain("box-shadow: inset 3px 0 0 var(--decorative-blue)");
    expect(pageStyles).not.toContain("border-bottom: 1px solid var(--border-subtle)");
    expect(pageStyles).not.toContain(".quick-draft-sidebar > footer");
  });

  it("leaves popup shape and interaction states to the shared menu components", () => {
    expect(pageStyles).not.toContain("quick-draft-menu");
    expect(pageStyles).not.toContain("quick-draft-save-action");
  });
});
