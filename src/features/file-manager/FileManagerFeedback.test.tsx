import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { DirectoryEntry, FileSearchResponse } from "../../lib/ipc/bindings";
import { FileViewControls } from "./FileViewControls";
import { FileEntryPane } from "./FileEntryPane";
import { FileSearchResults } from "./FileSearchResults";

const noop = () => {};
const entry: DirectoryEntry = {
  entryRef: "file-a", name: "笔记.txt", displayPath: "D:\\fixture\\笔记.txt",
  isDirectory: false, isSymlink: false, isHidden: false, sizeBytes: 32,
  modifiedAt: null, permissions: null, userId: null, groupId: null,
};
const pane = (overrides: Partial<Parameters<typeof FileEntryPane>[0]> = {}) => renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}>{createElement(FileEntryPane, {
  title: "当前目录", entries: [], view: "grid", sort: "nameAsc", loading: false,
  error: null, selectedRef: null, clipboardAvailable: false, currentDirectoryRef: "root",
  onSelect: noop, onOpen: noop, onCopy: noop, onCut: noop, onPaste: noop,
  onRename: noop, onDelete: noop, onReveal: noop, onCreate: noop, onAction: noop, onSearch: noop, onSystemMenu: noop,
  onRefresh: noop, tree: false, showHidden: false, revision: 0, ...overrides,
})}</QueryClientProvider>);
const response: FileSearchResponse = { requestId: "search", items: [{ ...entry, driveId: "D", parentPath: "D:\\fixture" }], totalCount: 2, offset: 0, hasMore: true, partial: false, elapsedMs: 2 };
const search = (loading: boolean, error: string | null, result: FileSearchResponse | null) => renderToStaticMarkup(createElement(FileSearchResults, {
  loading, error, response: result, onSelect: noop, onLoadMore: noop, onRetry: noop, onClear: noop,
}));

describe("directory toolbar", () => {
  it("keeps the toolbar icon-only and exposes names and hints without opening More", () => {
    const html = renderToStaticMarkup(
      <FileViewControls
        path={"D:\\fixture"}
        view="auto"
        tree={false}
        showNext
        sort="nameAsc"
        showHidden={false}
        onNavigate={noop}
        onView={noop}
        onTree={noop}
        onNext={noop}
        onSort={noop}
        onToggleHidden={noop}
      />,
    );
    const buttons = html.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(buttons).toHaveLength(7);
    for (const button of buttons) {
      expect(button).toMatch(/aria-label="[^"]+"/);
      expect(button).toMatch(/title="[^"]+"/);
      expect(button).toContain("<svg");
      expect(button.replace(/<[^>]+>/g, "").trim()).toBe("");
    }
    expect(html).toContain('aria-label="更多"');
    expect(html).not.toContain("目录层级");
    expect(html).not.toContain("显示隐藏的项目");
  });
});

describe("file manager recoverable feedback", () => {
  it("distinguishes a denied directory from an empty one", () => {
    const html = pane({ error: "没有读取权限" });
    expect(html).toContain('role="alert"');
    expect(html).toContain("没有读取权限");
    expect(html).toContain("重试");
    expect(html).not.toContain("此目录为空");
  });
  it("offers creation only when an empty directory is ready", () => {
    expect(pane()).toContain("新建文件夹");
    const html = pane({ loading: true, currentDirectoryRef: "" });
    expect(html).toContain("正在加载目录");
    expect(html).not.toContain("此目录为空");
  });
  it("exposes selected file semantics and the complete path", () => {
    const html = pane({ entries: [entry], selectedRef: entry.entryRef });
    expect(html).toContain('role="listbox"');
    expect(html).toContain('role="option"');
    expect(html).toContain('aria-selected="true"');
    expect(html).toContain(entry.displayPath);
  });
  it("keeps the result viewport mounted while loading another page", () => {
    const html = search(true, null, response);
    expect(html).toContain("file-search-result-scroll");
    expect(html).toContain("正在加载…");
    expect(html).not.toContain("正在由 Everything 检索");
  });
  it("retains earlier results and offers retry after append failure", () => {
    const html = search(false, "检索超时", response);
    expect(html).toContain("file-search-result-scroll");
    expect(html).toContain("已加载的结果仍保留");
    expect(html).toContain("重试");
  });
  it("provides a recovery action for a failed initial search", () => {
    const html = search(false, "服务不可用", null);
    expect(html).toContain("服务不可用");
    expect(html).toContain("重试搜索");
    expect(html).not.toContain("file-search-result-scroll");
  });
});
