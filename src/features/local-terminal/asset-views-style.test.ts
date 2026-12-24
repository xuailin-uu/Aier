/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const assetViews = readFileSync(new URL("./AssetViews.tsx", import.meta.url), "utf8");
const assetEditor = readFileSync(new URL("./AssetEditor.tsx", import.meta.url), "utf8");
const assetStyles = readFileSync(new URL("./terminal-assets.css", import.meta.url), "utf8");
const terminalAssets = readFileSync(new URL("./TerminalAssets.tsx", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("资产列表选择与菜单交互", () => {
  it("树行与搜索框右侧对齐并在折叠时保留树状态", () => {
    expect(assetStyles).toContain("margin-inline-end: calc(-1 * var(--terminal-scrollbar-width))");
    expect(assetStyles).toContain("padding-inline-end: var(--terminal-scrollbar-width)");
    expect(terminalAssets).toContain("hidden={collapsed}");
    expect(terminalAssets).toContain("sidebar.current?.collapse()");
    expect(terminalAssets).toContain("sidebar.current?.expand()");
  });

  it("列菜单替换独立目录按钮，表头、行和虚拟占位使用同一列顺序", () => {
    expect(assetViews).not.toContain('title="添加目录"');
    expect(assetViews).toContain('aria-label="调整列"');
    expect(assetViews).toContain("arrayMove(order, from, to)");
    expect(assetViews).toContain('columns.length === 1 && columns[0] === key');
    expect(assetViews.match(/columns\.map\(/g)).toHaveLength(3);
    expect(assetViews.match(/colSpan=\{columns.length\}/g)).toHaveLength(2);
  });

  it("按云文档分栏布局区分左栏与内容，选中反馈由整行提供", () => {
    expect(terminalAssets).toContain("terminal-assets-workspace split-pane-page");
    expect(terminalAssets).toContain('defaultSize="18rem" minSize="14rem" maxSize="45%"');
    expect(assetStyles).not.toContain("--conversation-list-");
    expect(assetViews).toContain('colorBgContainer: "var(--split-pane-sidebar-background)"');
    expect(assetViews).toContain('nodeHoverBg: "transparent", nodeSelectedBg: "transparent"');
    expect(assetStyles).toMatch(/\.terminal-asset-sidebar \{[^}]*background: var\(--split-pane-sidebar-background\);/s);
    const listStyles = readFileSync(new URL("../../styles/list-page.css", import.meta.url), "utf8");
    expect(assetViews).toContain('className="ui-list-page terminal-asset-list"');
    expect(listStyles).toMatch(/\.ui-list-page \{[^}]*padding: var\(--space-5\);/s);
    expect(assetStyles).toMatch(/\.terminal-asset-list \{[^}]*background: var\(--split-pane-content-background\);/s);
    expect(assetStyles).toContain(".ant-tree-treenode:is(:hover, :focus-within) { background: var(--split-pane-item-hover); }");
    expect(assetStyles).toContain(":has(> .ant-tree-node-selected)) { background: var(--split-pane-item-selected); }");
    expect(assetStyles).toContain(".terminal-asset-table tbody tr:hover { background: var(--split-pane-item-hover); }");
    expect(assetStyles).toContain('tr:is(:active, [aria-selected="true"]) { background: var(--split-pane-item-selected); }');
    expect(assetStyles).not.toContain(".terminal-asset-table tbody tr:nth-child(even)");
    expect(assetStyles).not.toContain(".copy-button__label");
  });

  it("树行间距和表格行高与两个虚拟列表的估算一致", () => {
    expect(tokens).toContain("--cloud-list-row-height: 36px;");
    expect(tokens).toContain("--cloud-list-row-gap: 2px;");
    expect(assetViews).toContain("titleHeight: 36, indentSize: 16");
    expect(assetViews).toContain("itemHeight={38} virtual");
    expect(assetStyles).toMatch(/\.ant-tree-treenode \{[^}]*height: var\(--cloud-list-row-height\);[^}]*margin: 0 0 var\(--cloud-list-row-gap\);/s);
    expect(tokens).toContain("--terminal-asset-row-height: 52px;");
    expect(assetViews).toContain("estimateSize: () => 52");
    expect(assetStyles).toContain('tr:not([aria-hidden="true"]) { height: var(--terminal-asset-row-height); }');
    expect(assetStyles).toContain("width: calc(100% - var(--terminal-scrollbar-width));");
  });

  it("普通按钮使用分栏状态色并保留提交按钮的主要操作语义", () => {
    expect(assetStyles).toContain(".icon-button:not(:disabled):hover");
    expect(assetStyles).toContain("background: var(--split-pane-button-hover);");
    expect(assetStyles).toContain('.icon-button:not(:disabled):is(:active, [aria-pressed="true"], [data-state="open"])');
    expect(assetStyles).toContain("opacity: var(--control-disabled-opacity);");
    expect(assetEditor).toContain('className="button button--primary" type="submit"');
    expect(assetEditor).not.toContain("button--edit");
    expect(assetStyles).not.toContain("--edit-action-background");
    expect(assetStyles).not.toContain("--edit-action-foreground");
  });

  it("键盘聚焦资产树时仅为活动行提供内焦点框", () => {
    expect(assetStyles).toContain(".ant-tree-list:focus-visible .ant-tree-treenode-active");
    expect(assetStyles).toContain("outline-offset: var(--focus-ring-inset-offset);");
    expect(assetStyles).not.toMatch(/\.ant-tree \.ant-tree-treenode-active \{/);
  });

  it("沿用云文档行首展开箭头并为叶节点保留图标对齐空间", () => {
    expect(assetViews).toContain('className="terminal-asset-tree-switcher-icon" size={12}');
    expect(assetStyles).toMatch(/\.ant-tree \.ant-tree-switcher \{[^}]*flex: 0 0 var\(--space-3\);/s);
    expect(assetStyles).not.toContain(".ant-tree-switcher-noop");
    expect(assetStyles).toMatch(/\.terminal-asset-tree-switcher-icon\[data-expanded="true"\] \{\s*transform: rotate\(90deg\);/);
    expect(assetStyles).toContain("width: var(--feature-sidebar-tree-icon-size);");
  });

  it("为每个树节点绑定对应资产的右键菜单", () => {
    expect(assetViews).toContain("function AssetTreeTitle");
    expect(assetViews).toContain("<AssetMenu asset={node.asset} actions={actions} onCreate={onCreate}>");
    expect(assetViews).toContain('titleRender={(node) => <AssetTreeTitle node={node}');
    expect(assetViews).not.toContain("<AssetMenu asset={selected} actions={actions}>");
  });

  it("左侧更多按钮复用当前资产的右键操作，独立于拖拽区域", () => {
    const title = assetViews.slice(assetViews.indexOf("function AssetTreeTitle"), assetViews.indexOf("function AssetRootDrop"));
    expect(title).toContain('title="更多"');
    expect(title).toContain('aria-label={`${node.asset.input.name} 更多`}');
    expect(title).toContain('<AssetMenuItems asset={node.asset} actions={actions} onCreate={onCreate} menu="dropdown" />');
    expect(assetViews).toContain('<AssetMenuItems {...props} menu="context" />');
    expect(title).toMatch(/\.\.\.draggable\.listeners[\s\S]*?<\/span>\s*<span\s+className="terminal-asset-tree-actions"/);
    for (const event of ["onPointerDown", "onClick", "onDoubleClick", "onKeyDown"]) {
      expect(title).toContain(event + "={event => event.stopPropagation()}");
    }
  });

  it("整行悬停、键盘聚焦或菜单展开时显示更多，保留行背景", () => {
    expect(tokens).toContain("--terminal-asset-action-size:");
    expect(assetStyles).toMatch(/\.terminal-asset-tree-actions \{[^}]*opacity: 0;[^}]*pointer-events: none;/);
    expect(assetStyles).toContain(".ant-tree-treenode:is(:hover, :has(:focus-visible)) .terminal-asset-tree-actions");
    expect(assetStyles).toContain(".ant-tree-list:focus-visible .ant-tree-treenode-active .terminal-asset-tree-actions");
    expect(assetStyles).toMatch(/\.terminal-asset-tree-actions:has\(\[data-state="open"\]\) \{[^}]*opacity: 1;[^}]*pointer-events: auto;/);
    expect(assetStyles).toMatch(/\.terminal-asset-tree-actions \.icon-button:not\(:disabled\)[^{]*\{[^}]*background: transparent;/);
  });

  it("创建与编辑不再选择所属目录，目录归属由资产树拖拽调整", () => {
    expect(assetEditor).not.toContain("所属目录");
    expect(assetEditor).not.toContain("assetDirectoryOptions");
    expect(assetEditor).toContain("const parentId = initial?.parentId ?? request.parentId;");
    expect(assetViews).toContain("useDraggable");
    expect(assetViews).toContain("useDroppable");
    expect(assetViews).toContain("拖到这里移出目录");
    expect(assetViews).toContain("移到此目录");
    expect(assetViews).toContain('const assetRootDropId = "asset-root";');
    expect(assetViews).toContain("const rootCollision = pointerCollisions.find((collision) => collision.id === assetRootDropId);");
    expect(assetViews).toContain('data-visible={visible ? "true" : "false"}');
    expect(assetViews).not.toContain("if (!visible) return null;");
    expect(assetViews).toContain("const movableDirectoryIds = useMemo");
    expect(assetViews).toContain("canReceive={movableDirectoryIds.has(node.asset.id)}");
    expect(terminalAssets).toContain('run({ type: "update", id: asset.id, input: { ...asset.input, parentId } })');
    expect(terminalAssets).not.toContain("request={editor} assets={assets}");
    expect(assetStyles).toMatch(/\.ant-tree-treenode:has\(\.terminal-asset-tree-title\.is-drop-target\) \{[^}]*outline: 1px solid var\(--drag-outline\);[^}]*background: var\(--split-pane-item-hover\);/s);
    expect(assetStyles).toMatch(/\.terminal-asset-root-drop\.is-drop-target \{[^}]*border-color: var\(--drag-outline\);[^}]*background: var\(--split-pane-item-hover\);/s);
    expect(assetStyles).toMatch(/\.terminal-asset-root-drop \{[^}]*opacity: 0;[^}]*pointer-events: none;[^}]*visibility: hidden;/s);
    expect(assetStyles).toMatch(/\.terminal-asset-root-drop\[data-visible="true"\] \{[^}]*opacity: 1;[^}]*pointer-events: auto;[^}]*visibility: visible;/s);
  });

  it("在目录右键菜单中提供绑定当前目录的新建资产二级菜单", () => {
    const menuStart = assetViews.indexOf("function AssetMenu");
    const menuEnd = assetViews.indexOf("export function CreateAssetMenu", menuStart);
    const menu = assetViews.slice(menuStart, menuEnd);

    expect(menu).toContain('asset.input.target.kind === "directory"');
    expect(menu).toContain("ContextMenuSub : DropdownMenuSub");
    expect(menu).toContain("<Sub>");
    expect(menu).toContain("<SubTrigger disabled={actions.pending}><FolderPlus size={14} />新建资产</SubTrigger>");
    expect(menu).toContain('onCreate("directory", asset.id)');
    expect(menu).toContain('onCreate("localTerminal", asset.id)');
    expect(menu).toContain('onCreate("ssh", asset.id)');
    expect(terminalAssets).toContain("const onCreate = (kind: AssetKind, parentId?: string | null) =>");
    expect(terminalAssets).toContain("parentId !== undefined ? parentId");
  });

  it("统一搜索框焦点和顶部图标按钮并同时脱敏名称与 Host", () => {
    const toolbarStart = assetViews.indexOf('<header className="ui-list-toolbar terminal-asset-list__toolbar">');
    const toolbarEnd = assetViews.indexOf("</header>", toolbarStart);
    const toolbar = assetViews.slice(toolbarStart, toolbarEnd);

    expect(assetViews.match(/<SearchField\b/g)).toHaveLength(2);
    expect(assetViews).toContain('clearLabel="清空资产树搜索"');
    expect(assetViews).toContain('clearLabel="清空资产列表搜索"');
    expect(assetViews).not.toContain("searchOpen");
    expect(assetStyles).toContain(".terminal-assets-workspace .feature-sidebar-search");
    expect(toolbar).toContain('<CreateAssetMenu compact onCreate={onCreate}');
    expect(toolbar).toContain('title="返回主目录资产列表"');
    expect(toolbar).toContain('<ChevronLeft size={16} aria-hidden="true" />');
    expect(toolbar).toContain('title={sensitiveFieldsMasked ? "显示完整名称和 Host" : "脱敏名称和 Host"}');
    expect(toolbar).toContain("aria-pressed={sensitiveFieldsMasked}");
    expect(toolbar).toContain("sensitiveFieldsMasked ? <Eye size={16} /> : <EyeOff size={16} />");
    expect(assetViews).toContain("const displayedName = sensitiveFieldsMasked ? maskAssetValue(asset.input.name) : asset.input.name;");
    expect(assetViews).toContain("const displayedHost = target.kind === \"ssh\" ? sensitiveFieldsMasked ? maskAssetValue(target.host) : target.host : null;");
    expect(assetViews).toContain('title={`${displayedName} · ${assetKindLabels[target.kind]}`}');
    expect(assetViews).not.toContain('title={`${asset.input.name} · ${assetKindLabels[target.kind]}`}');
  });

  it("编辑项使用普通菜单样式并将删除项置底", () => {
    const menuStart = assetViews.indexOf("function AssetMenu");
    const menuEnd = assetViews.indexOf("export function CreateAssetMenu", menuStart);
    const menu = assetViews.slice(menuStart, menuEnd);

    expect(menu).not.toContain("terminal-asset-menu-edit");
    expect(assetStyles).not.toContain(".terminal-asset-menu-edit");
    expect(menu).toContain("ContextMenuSeparator : DropdownMenuSeparator");
    expect(menu).toContain("<Separator />");
    expect(menu.indexOf("<Separator />")).toBeLessThan(menu.indexOf("<Trash2"));
    expect(menu.indexOf("<RefreshCw")).toBeLessThan(menu.indexOf("<Trash2"));
    expect(menu.trim()).toMatch(/<Trash2 size=\{14\} \/>删除<\/Item>\s*<\/>;\s*\}$/);
  });

  it("左右资产列表双击 SSH 时统一打开终端而不是编辑", () => {
    expect(assetViews).toContain("onDoubleClick={(_, node) => actions.onOpen(node.asset)}");
    expect(assetViews).toContain("onDoubleClick={() => actions.onOpen(asset)}");
    expect(assetViews).toContain('disabled={asset.input.target.kind === "directory" || actions.pending}');
    expect(terminalAssets).toContain("else { const error = onOpenAsset(asset);");
    expect(terminalAssets).not.toContain("else onEdit(asset);");
  });

  it("固定表头和可见资产行仅使用水平分隔线，虚拟占位行不加边框", () => {
    const tableStyles = readFileSync(new URL("../../components/ui/table.css", import.meta.url), "utf8");
    expect(assetViews).toContain('<Table variant="list" className="terminal-asset-table"');
    expect(tableStyles).toMatch(/\.ui-table-sticky\) > thead \{[^}]*position: sticky;[^}]*background: var\(--split-pane-content-background\);/s);
    expect(tableStyles).toContain("border-bottom: var(--table-row-divider-width) solid var(--border-subtle);");
    expect(tableStyles).toMatch(/\.ui-list-table > tbody > tr\[aria-hidden="true"\] \{[^}]*border: 0;/s);
  });

  it("仅在资产列表可见时每五秒探测 SSH 延迟并清理后台任务", () => {
    expect(assetViews).toContain('typeof IntersectionObserver === "undefined"');
    expect(assetViews).toContain("enabled: latencyEnabled");
    expect(assetViews).toContain("refetchInterval: latencyEnabled ? 5_000 : false");
    expect(assetViews).toContain("refetchIntervalInBackground: false");
    expect(assetViews).toContain("commands.cancelTerminalAssetLatencyProbe(latencyOwnerRef.current)");
    expect(assetViews).toContain('className="terminal-asset-latency is-reachable"');
    expect(assetViews).toContain('className="terminal-asset-latency is-timeout"');
    expect(assetViews).toContain(">timeout</span>");
    expect(assetStyles).toContain(".terminal-asset-latency.is-reachable { color: var(--success); }");
    expect(assetStyles).toContain(".terminal-asset-latency.is-timeout { color: var(--destructive); }");
  });

  it("Host 右侧复用 CopyButton 图标按钮且不触发行双击打开", () => {
    expect(assetViews).toContain('<CopyButton iconOnly text={target.host}');
    expect(assetViews).toContain('aria-label="复制主机"');
    expect(assetViews).toContain("onDoubleClick={(event) => event.stopPropagation()}");
  });
});
