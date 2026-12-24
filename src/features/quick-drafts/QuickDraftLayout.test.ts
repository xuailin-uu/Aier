import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./QuickDraftPage.tsx", import.meta.url), "utf8");
const textEditorSource = readFileSync(
  new URL("../../components/editors/TextCodeEditor.tsx", import.meta.url),
  "utf8",
);
const pageStyles = readFileSync(new URL("./quick-drafts.css", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensStyles = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const textEditorStyles = readFileSync(
  new URL("../../components/editors/text-code-editor.css", import.meta.url),
  "utf8",
);
const searchStyles = readFileSync(new URL("../../components/editors/editor-search.css", import.meta.url), "utf8");
const markdownMenuSource = readFileSync(
  new URL("./MarkdownContextMenu.tsx", import.meta.url),
  "utf8",
);
const wangMarkdownSource = readFileSync(
  new URL("./WangMarkdownEditor.tsx", import.meta.url),
  "utf8",
);
const wangMarkdownStyles = readFileSync(
  new URL("./wang-markdown-editor.css", import.meta.url),
  "utf8",
);
const resizableSource = readFileSync(
  new URL("../../components/ui/Resizable.tsx", import.meta.url),
  "utf8",
);

describe("quick draft integration", () => {
  it("routes Markdown drafts to wangEditor and other drafts to the shared text editor", () => {
    expect(pageSource).toContain("<TextCodeEditor");
    expect(pageSource).toContain("<WangMarkdownEditor");
    expect(pageSource).toContain("isMarkdownDraft(activeDraft.name)");
    expect(pageSource).not.toContain("<MarkdownFindBar");
  });

  it("reuses the accessible resizable panels for the file list and editor boundary", () => {
    expect(pageSource).toContain("<ResizablePanelGroup");
    expect(pageSource).toContain('orientation="horizontal"');
    expect(pageSource).toContain('defaultSize="15.5rem"');
    expect(pageSource).toContain('minSize="12rem"');
    expect(pageSource).toContain('<ResizableHandle className="quick-draft-resizable-handle" aria-label="调整随手记列表宽度" />');
    expect(resizableSource).toContain('from "react-resizable-panels"');
    expect(resizableSource).toContain('data-slot="resizable-handle"');
    expect(resizableSource).toContain('data-resize-divider=""');
    expect(pageStyles).not.toContain("grid-template-columns: 15.5rem");
    expect(pageStyles).toContain(
      "--quick-draft-list-columns: minmax(4rem, 1fr) 3.5rem minmax(2.5rem, .8fr)",
    );
    expect(pageStyles).toMatch(
      /\.quick-draft-list\s*\{[^}]*overflow-x: hidden;[^}]*overflow-y: auto;/s,
    );
  });

  it("uses wangEditor default mode with its complete toolbar and Markdown input plugin", () => {
    expect(pageSource).toContain("<WangMarkdownEditor");
    expect(wangMarkdownSource).toContain('from "@wangeditor/editor-for-react"');
    expect(wangMarkdownSource).toContain("Boot.registerModule(markdownModule)");
    expect(wangMarkdownSource).toContain("<Toolbar");
    expect(wangMarkdownSource).toContain('mode="default"');
    expect(wangMarkdownSource).toContain("useMemo<Partial<IToolbarConfig>>(() => ({}), [])");
    expect(wangMarkdownSource).not.toContain("excludeKeys");
  });

  it("keeps the toolbar and editable area as direct siblings for native fullscreen", () => {
    expect(wangMarkdownSource).toContain("ref={editorContainerRef}");
    expect(wangMarkdownSource).toMatch(/<Toolbar[\s\S]*?\/>\s*<Editor/);
    expect(wangMarkdownSource).not.toContain('className="quick-draft-wang-editor__body"');
    expect(wangMarkdownStyles).toMatch(
      /\.quick-draft-wang-editor\.w-e-full-screen-container\s*\{[^}]*z-index: var\(--z-dialog\);[^}]*display: grid !important;/s,
    );
  });

  it("switches the fullscreen action to an accessible exit state", () => {
    expect(wangMarkdownSource).toContain("<Maximize2");
    expect(wangMarkdownSource).toContain("<Minimize2");
    expect(wangMarkdownSource).toContain('const label = fullScreen ? "取消全屏" : "全屏"');
    expect(wangMarkdownSource).toContain('button.setAttribute("aria-pressed", fullScreen ? "true" : "false")');
    expect(wangMarkdownSource).toContain('editor.on("fullScreen", handleFullScreen)');
    expect(wangMarkdownSource).toContain('editor.off("unFullScreen", handleUnFullScreen)');
    expect(wangMarkdownStyles).toContain(
      '> svg:not(.quick-draft-wang-editor__fullscreen-icon)',
    );
  });

  it("gives each native wangEditor heading level a visible semantic size", () => {
    const headingSizes = ["2xl", "xl", "lg", "base", "sm"];

    headingSizes.forEach((size, index) => {
      expect(wangMarkdownStyles).toContain(
        `.quick-draft-wang-editor__content [data-slate-editor] h${index + 1} { font-size: var(--text-${size}); }`,
      );
    });
    expect(wangMarkdownStyles).not.toContain('[data-slate-editor="true"]');
  });

  it("keeps the capacity counter at the editor edge and renders a tocbot outline", () => {
    expect(wangMarkdownSource).toContain('import tocbot from "tocbot"');
    expect(wangMarkdownSource).toContain("tocbot.init({");
    expect(wangMarkdownSource).toContain('headingSelector: "h1, h2, h3, h4, h5"');
    expect(wangMarkdownSource).toContain("hasInnerContainers: false");
    expect(wangMarkdownSource).toContain("disableTocScrollSync: true");
    expect(wangMarkdownSource).toContain("new MutationObserver(scheduleOutlineRefresh)");
    expect(wangMarkdownSource).toContain('outline.addEventListener("click", outlineClickHandler)');
    expect(wangMarkdownSource).toContain("scrollContainer.scrollTo({");
    expect(wangMarkdownSource).toContain("outlineSyncSuppressedUntil = performance.now() + outlineClickScrollSuppression");
    expect(wangMarkdownSource).toContain('scrollContainer.addEventListener("scroll", editorScrollHandler');
    expect(wangMarkdownSource).toContain("const centeredOutlineTop = outline.scrollTop");
    expect(wangMarkdownSource).toContain("- (outline.clientHeight - activeRect.height) / 2");
    expect(wangMarkdownSource).toContain("outline.scrollTo({");
    expect(wangMarkdownSource).toContain('editorScrollElement.removeEventListener("scroll", editorScrollHandler)');
    expect(wangMarkdownSource).toContain('outlineElement.removeEventListener("click", outlineClickHandler)');
    expect(wangMarkdownSource).toContain("tocbot.destroy()");
    expect(wangMarkdownSource).toContain('className="quick-draft-wang-editor__outline"');
    expect(wangMarkdownSource).toContain('className="quick-draft-wang-editor__toc"');
    expect(wangMarkdownStyles).toMatch(
      /\.quick-draft-wang-editor__content \{[^}]*height: 100%;[^}]*overflow: hidden;/s,
    );
    expect(wangMarkdownStyles).toMatch(
      /\.quick-draft-wang-editor__content \.w-e-max-length-info \{[^}]*right: var\(--space-3\);[^}]*bottom: var\(--space-2\);/s,
    );
    expect(wangMarkdownStyles).toContain("grid-template-columns: minmax(0, 1fr) clamp(10rem, 17vw, 14rem)");
    expect(wangMarkdownStyles).toContain(".quick-draft-wang-editor__toc .toc-link.is-active-link");
    expect(wangMarkdownStyles).toContain('.quick-draft-wang-editor__content [data-slate-editor]:focus-visible { outline: 0; }');
    expect(wangMarkdownStyles).not.toContain("box-shadow: inset 0 0 0 var(--focus-ring-width) var(--ring)");
  });

  it("publishes recovery and editor metrics to both global status slots", () => {
    expect(pageSource).toContain('useStatusBarTargets("/files/drafts")');
    expect(pageSource).toContain("quickDraftLineEndingLabel");
    expect(pageSource).toContain("quickDraftEncodingLabel");
  });

  it("keeps text editing, search, replace, context actions and save in the shared editor", () => {
    expect(pageSource).toContain("<TextCodeEditor");
    expect(textEditorSource).toContain("toggleEditorSearch(view)");
    expect(textEditorSource).toContain('Find: "搜索"');
    expect(textEditorSource).toContain('"replace all": "全部替换"');
    expect(textEditorSource).toContain("<ContextMenuItem");
    expect(textEditorSource).toContain("<Trash2 size={14} /> 删除");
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
    expect(pageSource).toContain('className="icon-button quick-draft-new"');
    expect(pageSource).not.toContain("<span>新建文件</span>");
    expect(pageStyles).not.toContain(".quick-draft-sidebar__header .quick-draft-new");
    expect(pageSource).not.toContain('<DropdownMenuContent className=');
  });

  it("reuses the shared confirmation dialog for deleting a draft", () => {
    expect(pageSource).toContain("<ConfirmDialog");
    expect(pageSource).toContain('confirmLabel="删除草稿"');
    expect(pageSource).not.toContain("<AlertDialog.Root");
    expect(pageStyles).not.toContain("quick-draft-dialog");
  });

  it("renders a three-column file table with shared row context actions", () => {
    expect(pageSource).toContain('<span role="columnheader">文件名</span>');
    expect(pageSource).toContain('<span role="columnheader">扩展名</span>');
    expect(pageSource).toContain('<span role="columnheader">路径</span>');
    expect(pageSource).toContain("<ContextMenuContent");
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

  it("keeps rename focus after the context menu closes and allows title-click editing", () => {
    expect(pageSource).toContain("renameFromContextMenuRef.current = fromContextMenu");
    expect(pageSource).toContain("<ContextMenuContent onCloseAutoFocus={(event) => {");
    expect(pageSource).toContain("event.preventDefault();");
    expect(pageSource).toContain("beginRename(draft, true)");
    expect(pageSource).toContain("if (renamingId !== activeDraft.id) beginRename(activeDraft);");
    expect(pageSource).toContain('title="点击编辑文件名"');
    expect(pageSource).toContain("if (cancelRenameRef.current)");
    expect(pageSource).toContain("cancelRenameRef.current = true");
    expect(pageStyles).toContain(".quick-draft-title input[readonly] { cursor: text; }");
  });

  it("keeps editor selection and reusable focus states", () => {
    expect(pageStyles).toContain("--terminal-cursor: var(--foreground)");
    expect(pageStyles).toContain("var(--decorative-blue) 38%");
    expect(wangMarkdownStyles).toContain('.quick-draft-wang-editor__content [data-slate-editor] *::selection');
    expect(wangMarkdownStyles).toContain("background-color: var(--selection) !important");
    expect(appStyles).toMatch(/\.search-field \{[^}]*border-radius: var\(--radius-sm\)/);
    expect(textEditorStyles).toContain(".cm-selectionBackground");
    expect(searchStyles).toContain("border-color: var(--ring)");
    expect(pageStyles).not.toMatch(/#[0-9a-f]{3,8}/i);
  });

  it("uses the white semantic surface for text editing and one-pixel search focus borders", () => {
    expect(pageSource).toContain('data-kind={markdown ? "markdown" : "text"}');
    expect(pageStyles).toContain(
      '.quick-draft-editor[data-kind="text"] { --code-background: var(--background); background: var(--background); }',
    );
    expect(appStyles).toMatch(
      /\.search-field:has\(input:focus\)\s*\{[^}]*border-color: var\(--ring\);[^}]*outline: 0;/s,
    );
    expect(pageStyles).toContain(
      ".quick-draft-page .text-code-editor .cm-search input:focus-visible { border-color: var(--decorative-blue); outline: 0; }",
    );
    expect(searchStyles).toContain("border: 1px solid var(--input)");
  });

  it("uses shared list surfaces with distinct hover and selected backgrounds", () => {
    expect(pageStyles).toContain("font-size: var(--text-sm)");
    expect(pageStyles).toContain(".quick-draft-row.is-active");
    expect(pageStyles).toContain("background: var(--draft-list-background)");
    expect(pageStyles).toContain("background: var(--draft-list-row-active)");
    expect(pageStyles).not.toContain("box-shadow: inset 3px 0 0 var(--decorative-blue)");
    expect(tokensStyles).toContain("--draft-list-background: var(--split-pane-sidebar-background)");
    expect(tokensStyles).toContain("--draft-list-row-active: var(--split-pane-item-selected)");
    expect(pageStyles).not.toContain("border-bottom: 1px solid var(--border-subtle)");
    expect(pageStyles).not.toMatch(
      /\.quick-draft-sidebar__header\s*\{[^}]*border-bottom:/s,
    );
    expect(pageStyles).not.toContain(".quick-draft-sidebar > footer");
  });

  it("uses the shared semantic delete-button treatment", () => {
    expect(appStyles).toContain("color: var(--delete-action-foreground)");
    expect(appStyles).toContain("background: var(--delete-action-background)");
  });

  it("leaves popup shape and interaction states to the shared menu components", () => {
    expect(pageStyles).not.toContain("quick-draft-menu");
    expect(pageStyles).not.toContain("quick-draft-save-action");
  });
});
