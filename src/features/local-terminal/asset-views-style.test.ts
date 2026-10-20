/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const assetViews = readFileSync(new URL("./AssetViews.tsx", import.meta.url), "utf8");
const assetEditor = readFileSync(new URL("./AssetEditor.tsx", import.meta.url), "utf8");
const assetStyles = readFileSync(new URL("./terminal-assets.css", import.meta.url), "utf8");
const terminalAssets = readFileSync(new URL("./TerminalAssets.tsx", import.meta.url), "utf8");
const sharedTable = readFileSync(new URL("../../components/ui/Table.tsx", import.meta.url), "utf8");

describe("资产列表选择与菜单交互", () => {
  it("背景、悬停和选中态与 AI 会话列表保持一致", () => {
    expect(assetViews).toContain('colorBgContainer: "var(--conversation-list-background)"');
    expect(assetViews).toContain('nodeHoverBg: "var(--conversation-list-item-hover)"');
    expect(assetViews).toContain('nodeSelectedBg: "var(--conversation-list-selected)"');
    expect(assetViews).toContain('nodeSelectedColor: "var(--foreground)"');
    expect(assetStyles).toMatch(
      /\.terminal-asset-sidebar \{[^}]*background: var\(--conversation-list-background\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-node-content-wrapper:hover \{[^}]*background: var\(--conversation-list-item-hover\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-node-content-wrapper\.ant-tree-node-selected \{[^}]*background: var\(--conversation-list-selected\);[^}]*color: var\(--foreground\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-list \{[^}]*background: var\(--conversation-list-background\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-table tbody tr \{[^}]*background: transparent;/s,
    );
    expect(assetStyles).not.toContain(".terminal-asset-table tbody tr:nth-child(even)");
    expect(assetStyles).toContain(
      ".terminal-asset-table tbody tr:hover { background: var(--conversation-list-item-hover); }",
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-table tbody tr\[data-state="selected"\] \{[^}]*color: var\(--foreground\);[^}]*background: var\(--conversation-list-selected\);/s,
    );
  });

  it("页面按钮、编辑操作和拖拽反馈使用中性灰背景与前景色", () => {
    expect(assetStyles).toMatch(
      /\.terminal-assets-workspace \.icon-button:hover:not\(:disabled\),\s*\.terminal-asset-editor \.icon-button:hover:not\(:disabled\) \{[^}]*color: var\(--foreground\);[^}]*background: var\(--muted\);/s,
    );
    expect(assetEditor).toContain('className="button button--primary" type="submit"');
    expect(assetEditor).not.toContain("button--edit");
    expect(assetStyles).not.toContain("--edit-action-background");
    expect(assetStyles).not.toContain("--edit-action-foreground");
  });

  it("仅在键盘聚焦资产树时显示活动节点焦点框", () => {
    expect(assetStyles).toContain(
      ".terminal-asset-tree-context .ant-tree .ant-tree-list:focus-visible .ant-tree-treenode-active .ant-tree-node-content-wrapper",
    );
    expect(assetStyles).not.toMatch(
      /\.ant-tree \.ant-tree-treenode-active \.ant-tree-node-content-wrapper \{/,
    );
  });

  it("把目录展开开关放在列表项右侧", () => {
    expect(assetViews).toContain('switcherIcon={({ expanded: isExpanded }) => <ChevronRight className="terminal-asset-tree-switcher-icon"');
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-switcher \{[^}]*position: absolute;[^}]*right: var\(--space-1\);/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-switcher::before \{[^}]*inset: 0;[^}]*width: 100%;[^}]*height: 100%;/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-context \.ant-tree \.ant-tree-switcher \.terminal-asset-tree-switcher-icon \{[^}]*z-index: 1;[^}]*display: block;[^}]*width: 14px;[^}]*height: 14px;[^}]*margin: 0;/s,
    );
    expect(assetStyles).toMatch(
      /\.terminal-asset-tree-switcher-icon\[data-expanded="true"\] \{\s*transform: rotate\(90deg\);\s*\}/,
    );
  });

  it("为每个树节点绑定对应资产的右键菜单", () => {
    expect(assetViews).toContain("function AssetTreeTitle");
    expect(assetViews).toContain("<AssetMenu asset={node.asset} actions={actions} onCreate={onCreate}>");
    expect(assetViews).toContain('titleRender={(node) => <AssetTreeTitle node={node}');
    expect(assetViews).not.toContain("<AssetMenu asset={selected} actions={actions}>");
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
    expect(assetStyles).toMatch(/\.terminal-asset-tree-title\.is-drop-target \{[^}]*outline: 1px solid var\(--ring\);[^}]*background: var\(--muted\);/s);
    expect(assetStyles).toMatch(/\.terminal-asset-root-drop\.is-drop-target \{[^}]*border-color: var\(--ring\);[^}]*background: var\(--muted\);/s);
    expect(assetStyles).toMatch(/\.terminal-asset-root-drop \{[^}]*opacity: 0;[^}]*pointer-events: none;[^}]*visibility: hidden;/s);
    expect(assetStyles).toMatch(/\.terminal-asset-root-drop\[data-visible="true"\] \{[^}]*opacity: 1;[^}]*pointer-events: auto;[^}]*visibility: visible;/s);
  });

  it("在目录右键菜单中提供绑定当前目录的新建资产二级菜单", () => {
    const menuStart = assetViews.indexOf("function AssetMenu");
    const menuEnd = assetViews.indexOf("export function CreateAssetMenu", menuStart);
    const menu = assetViews.slice(menuStart, menuEnd);

    expect(menu).toContain('asset?.input.target.kind === "directory"');
    expect(menu).toContain("<ContextMenuSub>");
    expect(menu).toContain("<ContextMenuSubTrigger disabled={actions.pending}><FolderPlus size={14} />新建资产</ContextMenuSubTrigger>");
    expect(menu).toContain('onCreate("directory", asset.id)');
    expect(menu).toContain('onCreate("localTerminal", asset.id)');
    expect(menu).toContain('onCreate("ssh", asset.id)');
    expect(terminalAssets).toContain("const onCreate = (kind: AssetKind, parentId?: string | null) =>");
    expect(terminalAssets).toContain("parentId !== undefined ? parentId");
  });

  it("统一搜索框焦点和顶部图标按钮并同时脱敏名称与 Host", () => {
    const toolbarStart = assetViews.indexOf('<header className="terminal-asset-list__toolbar">');
    const toolbarEnd = assetViews.indexOf("</header>", toolbarStart);
    const toolbar = assetViews.slice(toolbarStart, toolbarEnd);

    expect(assetStyles).toMatch(
      /\.terminal-asset-search input \{[^}]*border: 0;[^}]*outline: 0;[^}]*box-shadow: none;/s,
    );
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
    expect(menu.indexOf("<ContextMenuSeparator />")).toBeLessThan(menu.indexOf("<Trash2"));
    expect(menu.indexOf("<RefreshCw")).toBeLessThan(menu.indexOf("<Trash2"));
    expect(menu.indexOf("<Trash2")).toBeLessThan(menu.lastIndexOf("</ContextMenuContent>"));
  });

  it("左右资产列表双击 SSH 时统一打开终端而不是编辑", () => {
    expect(assetViews).toContain("onDoubleClick={(_, node) => actions.onOpen(node.asset)}");
    expect(assetViews).toContain("onDoubleClick={() => actions.onOpen(asset)}");
    expect(assetViews).toContain('disabled={!asset || asset.input.target.kind === "directory" || actions.pending}');
    expect(terminalAssets).toContain("else { const error = onOpenAsset(asset);");
    expect(terminalAssets).not.toContain("else onEdit(asset);");
  });

  it("在资产表作用域清除通用表头行边框，避免主题色分割线露出", () => {
    expect(sharedTable).toContain('className={cn("[&_tr]:border-b", className)}');
    expect(assetStyles).toMatch(
      /\.terminal-asset-table thead tr \{\s*border: 0;\s*\}/,
    );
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
    expect(assetViews).toContain('<CopyButton className="terminal-asset-host__copy" text={target.host}');
    expect(assetViews).toContain('aria-label="复制主机"');
    expect(assetViews).toContain("onDoubleClick={(event) => event.stopPropagation()}");
    expect(assetStyles).toMatch(
      /\.terminal-asset-host__copy\.copy-button \{[^}]*width: 1\.5rem;[^}]*background: transparent;/s,
    );
  });
});
