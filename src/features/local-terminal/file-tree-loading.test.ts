/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const fileTreeSource = readFileSync(new URL("./FileTree.tsx", import.meta.url), "utf8");
const localTerminalPageSource = readFileSync(
  new URL("./LocalTerminalPage.tsx", import.meta.url),
  "utf8",
);
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("终端文件树加载过渡", () => {
  it("刷新保留文件统计，拖动分栏时名称让位给固定尺寸图标", () => {
    const summary = fileTreeSource.slice(fileTreeSource.lastIndexOf('className="file-tree__summary"'), fileTreeSource.indexOf("{!remote && !scope.synchronized"));
    expect(summary).toContain("!loading &&");
    expect(summary).toContain("summary.directoryCount");
    expect(summary).not.toMatch(/缓存|刷新|读取|refreshing/);
    expect(appStyles).toMatch(/\.file-row__name > \.file-type-icon \{[^}]*flex: none;[^}]*width: var\(--terminal-file-icon-size\);[^}]*height: var\(--terminal-file-icon-size\);/s);
  });

  it("复用 Ant Design Skeleton 显示目录列表与目录范围加载状态", () => {
    expect(fileTreeSource).toContain('import Skeleton from "antd/es/skeleton";');
    expect(fileTreeSource).toContain("function FileTreeRowsSkeleton({");
    expect(fileTreeSource).toContain("export function FileTreeLoadingPlaceholder()");
    expect(fileTreeSource).toContain('<Skeleton.Input active block size="small"');
    expect(fileTreeSource).toContain("aria-busy={loading || refreshing}");
    expect(localTerminalPageSource).toContain("<FileTreeLoadingPlaceholder />");
  });

  it("骨架行根据文件树可视高度生成并在卸载时释放尺寸监听", () => {
    expect(fileTreeSource).toContain("Math.ceil(scrollContainer.clientHeight / FILE_ROW_HEIGHT)");
    expect(fileTreeSource).toContain("resizeObserver.observe(scrollContainer)");
    expect(fileTreeSource).toContain("return () => resizeObserver.disconnect()");
    expect(fileTreeSource).toContain("FILE_TREE_SKELETON_MAX_ROWS = 48");
    expect(fileTreeSource).toContain("file-tree__scroll--loading");
  });

  it("骨架行沿用文件表格动态列布局并约束每列内容宽度", () => {
    expect(appStyles).toMatch(
      /\.file-tree__skeleton-row \{[^}]*grid-template-columns: var\(--file-table-columns\);/s,
    );
    expect(appStyles).toMatch(
      /\.file-tree__skeleton-cell > \.ant-skeleton \{[^}]*width: 100%;[^}]*box-sizing: border-box;/s,
    );
    expect(appStyles).toMatch(
      /\.file-tree__skeleton-row \.ant-skeleton-input,[^}]*max-width: 100%;[^}]*height: 0\.75rem;/s,
    );
  });

  it("切换终端标签时保留会话级目录范围与文件树状态", () => {
    expect(localTerminalPageSource).toContain(
      "const SessionFileTree = memo(function SessionFileTree",
    );
    expect(localTerminalPageSource).toContain('queryKey: ["directory-scope", session.sessionId]');
    expect(localTerminalPageSource).toContain("gcTime: Infinity");
    expect(localTerminalPageSource).toContain("staleTime: Infinity");
    expect(localTerminalPageSource).toContain("refetchOnMount: false");
    expect(localTerminalPageSource).toContain('hidden={!visible} aria-hidden={!visible}');
    expect(localTerminalPageSource).not.toContain("gcTime: 0");
    expect(appStyles).toMatch(
      /\.terminal-file-tree-session\[hidden\] \{[^}]*display: none;/s,
    );
  });
});
