/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./PromptLibraryPage.tsx", import.meta.url), "utf8");
const preloadSource = readFileSync(new URL("./prompt-preload.ts", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("prompt card interactions and preloading", () => {
  it("moves card actions into the shared context menu", () => {
    expect(pageSource).toContain("<ContextMenu onOpenChange=");
    expect(pageSource).toContain('<ContextMenuItem variant="destructive"');
    expect(pageSource).toContain("memo(forwardRef<HTMLElement, PromptCardViewProps>");
    expect(pageSource).toContain("...articleProps");
    expect(pageSource).toContain("ref={ref}");
    expect(pageSource).not.toContain('<footer className="prompt-card__actions">');
  });

  it("keeps an icon-only copy action in the card header", () => {
    const headerStart = pageSource.indexOf('<header className="prompt-card__header">');
    const headerEnd = pageSource.indexOf("</header>", headerStart);
    const copyButton = pageSource.indexOf("<CopyButton", headerStart);

    expect(copyButton).toBeGreaterThan(headerStart);
    expect(copyButton).toBeLessThan(headerEnd);
    expect(appCss).toMatch(/\.prompt-card__copy \{[\s\S]*?width: 1\.75rem;[\s\S]*?background: transparent;/);
    expect(appCss).toContain(".prompt-card__copy .copy-button__label");
  });

  it("uses a faded preview edge and preloads content plus the editor asynchronously", () => {
    expect(appCss).toMatch(/\.prompt-card__preview \{[\s\S]*?mask-image: linear-gradient/);
    expect(pageSource).toContain("new IntersectionObserver(");
    expect(pageSource).toContain('rootMargin: "280px 0px"');
    expect(preloadSource).toContain("queryClient.prefetchQuery");
    expect(preloadSource).toContain("loadPromptEditorModule");
    expect(preloadSource).toContain("requestIdleCallback");
  });
});

describe("提示词分栏与表格", () => {
  const table = readFileSync(new URL("./PromptMetadataTable.tsx", import.meta.url), "utf8");
  const css = readFileSync(new URL("./prompt-library.css", import.meta.url), "utf8");

  it("沿用云文档侧栏、分隔条和中性选中态", () => {
    expect(pageSource).toContain('className="search-field feature-sidebar-search"');
    expect(pageSource).toContain('className="feature-sidebar-menu split-pane-list-item"');
    expect(pageSource).toContain('<ResizableHandle aria-label="调整提示词侧栏宽度"');
    expect(css).toContain("var(--split-pane-sidebar-background)");
    expect(css).toContain("var(--split-pane-content-background)");
    expect(appCss).toContain("background: var(--prompt-badge-background)");
  });

  it("卡片拖动柄只在移入、键盘聚焦和拖拽时显示", () => {
    expect(appCss).toMatch(/\.prompt-card__drag-handle \{[^}]*opacity: 0;[^}]*pointer-events: none;/);
    expect(appCss).toMatch(/\.prompt-card-sortable:is\(:hover, :has\(:focus-visible\), \[data-drag-source\]\) \.prompt-card__drag-handle:not\(:disabled\) \{[^}]*opacity: 1;/);
    expect(pageSource).toContain("ref={setActivatorNodeRef}");
  });

  it("操作列和整行右键共用重命名与删除菜单", () => {
    expect(table).toContain("<ContextMenuTrigger asChild disabled={actionsDisabled}>");
    expect(table).toContain("<DropdownMenuTrigger asChild disabled={actionsDisabled}>");
    expect(table).toContain('title="更多操作"');
    expect(table).toContain('rowActions(item, "dropdown")');
    expect(table).toContain('rowActions(item, "context")');
    expect(table).toContain('<Item variant="destructive"');
    expect(table).not.toContain("prompt-metadata-buttons");
  });

  it("菜单打开时突出目标行，关闭后保留表格操作焦点", () => {
    expect(css).toContain('.prompt-metadata-more[data-state="open"]');
    expect(css).toContain("var(--split-pane-item-selected)");
    expect(table.match(/onCloseAutoFocus=\{keepFormFocus\}/g)).toHaveLength(2);
    expect(table).toContain('[data-item-id="${CSS.escape(previous.id)}"] .prompt-metadata-more');
  });

  it("分类和标签共用虚拟表格，表格内保留确认及取消操作", () => {
    expect(pageSource).toContain("<PromptMetadataTable");
    expect(table).toContain("useVirtualizer(");
    expect(table).toContain("<TableHeader>");
    expect(table).toContain("<TableBody>");
    expect(table).toContain("确认删除");
    expect(table).toContain('event.key === "Escape"');
    expect(table).not.toMatch(/Dialog|window\.confirm/);
  });
});
