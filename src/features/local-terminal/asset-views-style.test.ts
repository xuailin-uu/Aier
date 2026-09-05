/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const assetViews = readFileSync(new URL("./AssetViews.tsx", import.meta.url), "utf8");
const assetStyles = readFileSync(new URL("./terminal-assets.css", import.meta.url), "utf8");

describe("资产列表选择与菜单交互", () => {
  it("用中性灰背景和前景文本显示选中项", () => {
    expect(assetViews).toContain('nodeSelectedBg: "var(--muted)"');
    expect(assetViews).toContain('nodeSelectedColor: "var(--foreground)"');
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-node-content-wrapper\.ant-tree-node-selected \{[^}]*background: var\(--muted\);[^}]*color: var\(--foreground\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-table tbody tr\[data-state="selected"\] \{[^}]*color: var\(--foreground\);[^}]*background: var\(--muted\);/s,
    );
  });

  it("把目录展开开关放在列表项右侧", () => {
    expect(assetViews).toContain('switcherIcon={({ expanded: isExpanded }) => <ChevronRight className="terminal-asset-tree-switcher-icon"');
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-switcher \{[^}]*position: absolute;[^}]*right: var\(--space-1\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-switcher-icon\[data-expanded="true"\] \{\s*transform: rotate\(90deg\);\s*\}/,
    );
  });

  it("为每个树节点绑定对应资产的右键菜单", () => {
    expect(assetViews).toContain('titleRender={(node) => <AssetMenu asset={node.asset} actions={actions}>');
    expect(assetViews).not.toContain("<AssetMenu asset={selected} actions={actions}>");
  });

  it("编辑项使用普通菜单样式并将删除项置底", () => {
    const menuStart = assetViews.indexOf("function AssetMenu");
    const menuEnd = assetViews.indexOf("export function CreateAssetMenu", menuStart);
    const menu = assetViews.slice(menuStart, menuEnd);

    expect(menu).not.toContain("terminal-asset-menu-edit");
    expect(assetStyles).not.toContain(".terminal-asset-menu-edit");
    expect(menu.indexOf("<ContextMenuSeparator />")).toBeLessThan(menu.indexOf("<Trash2"));
    expect(menu.indexOf("<RefreshCw")).toBeLessThan(menu.indexOf("<Trash2"));
    expect(menu.indexOf("<Trash2")).toBeLessThan(menu.lastIndexOf("</ContextMenuContent>"));
  });
});
