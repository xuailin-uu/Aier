import { arrayMove, SortableContext, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { assetIconColor } from "./ShellIcon";
import { useEffect, useMemo, useRef, useState, type ComponentRef, type ReactNode } from "react";
import { closestCenter, MeasuringStrategy, pointerWithin, useDroppable, type CollisionDetection, type DragEndEvent } from "@dnd-kit/core";
import { DragDropContext, useDraggableItem, useSortableDrag } from "../../components/ui/DragDrop";
import ConfigProvider from "antd/es/config-provider";
import Tree from "antd/es/tree";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp, Columns3, GripVertical, PanelLeftClose, ChevronRight, Copy, Eye, EyeOff, Folder, FolderOpen, FolderPlus, ChevronLeft, List, LocateFixed, Minimize2, MoreHorizontal, Pencil, Plus, RefreshCw, Search, Server, SquareArrowOutUpRight, TerminalSquare, TextCursorInput, Trash2, X } from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger, ContextMenuTrigger, CopyButton, DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type TerminalAsset, type TerminalAssetLatency } from "../../lib/ipc/bindings";
import { assetAncestors, assetDescendants, assetKindLabels, canMoveAsset, compareAssets, filteredTreeAssets, maskAssetValue, matchesAsset, type AssetKind } from "./asset-model";
import { commandData } from "./ipc";

export type AssetActions = {
  onOpen: (asset: TerminalAsset) => void;
  onEdit: (asset: TerminalAsset, renameOnly?: boolean) => void;
  onClone: (asset: TerminalAsset) => void;
  onDelete: (asset: TerminalAsset) => void;
  onMove: (asset: TerminalAsset, parentId: string | null) => Promise<boolean>;
  onRefresh: () => void;
  pending: boolean;
};

type AssetCreateAction = (kind: AssetKind, parentId?: string | null) => void;

export function AssetIcon({ asset, expanded = false }: { asset: TerminalAsset; expanded?: boolean }) {
  const kind = asset.input.target.kind;
  const Icon = kind === "directory" ? expanded ? FolderOpen : Folder : kind === "ssh" ? Server : TerminalSquare;
  return <Icon size={18} style={{ color: assetIconColor(asset.input.iconColor) }} className={`terminal-asset-icon terminal-asset-icon--${kind}`} aria-hidden="true" />;
}

type AssetMenuProps = { asset: TerminalAsset; actions: AssetActions; onCreate: AssetCreateAction };

function AssetMenu({ children, ...props }: AssetMenuProps & { children: ReactNode }) {
  return <ContextMenu>
    <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
    <ContextMenuContent className="terminal-scroll-surface">
      <AssetMenuItems {...props} menu="context" />
    </ContextMenuContent>
  </ContextMenu>;
}

function AssetMenuItems({ asset, actions, onCreate, menu }: AssetMenuProps & { menu: "context" | "dropdown" }) {
  const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
  const Separator = menu === "context" ? ContextMenuSeparator : DropdownMenuSeparator;
  const Sub = menu === "context" ? ContextMenuSub : DropdownMenuSub;
  const SubTrigger = menu === "context" ? ContextMenuSubTrigger : DropdownMenuSubTrigger;
  const SubContent = menu === "context" ? ContextMenuSubContent : DropdownMenuSubContent;
  return <>
    <Item disabled={asset.input.target.kind === "directory" || actions.pending} onSelect={() => actions.onOpen(asset)}><SquareArrowOutUpRight size={14} />新标签页打开</Item>
    {asset.input.target.kind === "directory" && <Sub>
      <SubTrigger disabled={actions.pending}><FolderPlus size={14} />新建资产</SubTrigger>
      <SubContent className="terminal-scroll-surface">
        <Item onSelect={() => onCreate("directory", asset.id)}><FolderPlus size={14} />目录</Item>
        <Item onSelect={() => onCreate("localTerminal", asset.id)}><TerminalSquare size={14} />本地终端</Item>
        <Item onSelect={() => onCreate("ssh", asset.id)}><Server size={14} />SSH</Item>
      </SubContent>
    </Sub>}
    <Item disabled={actions.pending} onSelect={() => actions.onEdit(asset)}><Pencil size={14} />编辑</Item>
    <Item disabled={actions.pending} onSelect={() => actions.onClone(asset)}><Copy size={14} />克隆</Item>
    <Item disabled={actions.pending} onSelect={() => actions.onEdit(asset, true)}><TextCursorInput size={14} />重命名</Item>
    <Item disabled={actions.pending} onSelect={actions.onRefresh}><RefreshCw size={14} />刷新</Item>
    <Separator />
    <Item variant="destructive" disabled={actions.pending} onSelect={() => actions.onDelete(asset)}><Trash2 size={14} />删除</Item>
  </>;
}

export function CreateAssetMenu({ onCreate, disabled = false, compact = false }: { onCreate: AssetCreateAction; disabled?: boolean; compact?: boolean }) {
  const [open, setOpen] = useState(false);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clear = () => { if (timerRef.current !== null) clearTimeout(timerRef.current); timerRef.current = null; };
  useEffect(() => clear, []);
  const leave = () => { clear(); timerRef.current = setTimeout(() => setOpen(false), 180); };
  return <DropdownMenu open={open} onOpenChange={setOpen} modal={false}>
    <DropdownMenuTrigger asChild><button className={compact ? "icon-button" : "button button--primary"} type="button" title="创建资产" aria-label="创建资产" disabled={disabled} onPointerEnter={(event) => { if (event.pointerType === "mouse" && !disabled) { clear(); setOpen(true); } }} onPointerLeave={leave}><Plus size={16} />{!compact && "创建资产"}</button></DropdownMenuTrigger>
    <DropdownMenuContent className="terminal-scroll-surface" align="end" onPointerEnter={clear} onPointerLeave={leave}>
      <DropdownMenuItem onSelect={() => onCreate("directory")}><FolderPlus size={15} />目录</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onCreate("localTerminal")}><TerminalSquare size={15} />本地终端</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onCreate("ssh")}><Server size={15} />SSH</DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>;
}

type AssetTreeNode = { key: string; title: string; asset: TerminalAsset; isLeaf: boolean; children: AssetTreeNode[] };

const assetRootDropId = "asset-root";

const assetCollisionDetection: CollisionDetection = (args) => {
  const pointerCollisions = pointerWithin(args);
  const rootCollision = pointerCollisions.find((collision) => collision.id === assetRootDropId);
  if (rootCollision) return [rootCollision];
  return pointerCollisions.length > 0 ? pointerCollisions : closestCenter(args);
};

function AssetTreeTitle({ node, expanded, canReceive, disabled, actions, onCreate }: {
  node: AssetTreeNode; expanded: boolean; canReceive: boolean; disabled: boolean;
  actions: AssetActions; onCreate: AssetCreateAction;
}) {
  const draggable = useDraggableItem({
    id: `asset:${node.asset.id}`,
    data: { kind: "asset", assetId: node.asset.id },
    disabled,
    preview: { label: node.asset.input.name, icon: <AssetIcon asset={node.asset} expanded={expanded} /> },
  });
  const droppable = useDroppable({ id: `asset-directory:${node.asset.id}`, data: { kind: "directory", parentId: node.asset.id }, disabled: disabled || !canReceive });
  return <AssetMenu asset={node.asset} actions={actions} onCreate={onCreate}>
    <span className="terminal-asset-tree-row" ref={droppable.setNodeRef}>
      <span ref={draggable.setNodeRef} data-drag-source={draggable.dragSource} className={`terminal-asset-tree-title${droppable.isOver ? " is-drop-target" : ""}`} title={node.asset.input.name} aria-label={`${node.asset.input.name}，点击选择，拖动移动`} {...draggable.attributes} {...draggable.listeners}>
        <AssetIcon asset={node.asset} expanded={expanded} /><span>{node.asset.input.name}</span>
        {droppable.isOver && <span className="terminal-asset-drop-label">移到此目录</span>}
      </span>
      <span
        className="terminal-asset-tree-actions"
        onPointerDown={event => event.stopPropagation()}
        onClick={event => event.stopPropagation()}
        onDoubleClick={event => event.stopPropagation()}
        onKeyDown={event => event.stopPropagation()}
      >
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button type="button" className="icon-button" title="更多" aria-label={`${node.asset.input.name} 更多`} disabled={disabled}>
              <MoreHorizontal size={16} aria-hidden="true" />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent className="terminal-scroll-surface" align="end">
            <AssetMenuItems asset={node.asset} actions={actions} onCreate={onCreate} menu="dropdown" />
          </DropdownMenuContent>
        </DropdownMenu>
      </span>
    </span>
  </AssetMenu>;
}

function AssetRootDrop({ visible, disabled }: { visible: boolean; disabled: boolean }) {
  const droppable = useDroppable({ id: assetRootDropId, data: { kind: "root", parentId: null }, disabled: disabled || !visible });
  return <div ref={droppable.setNodeRef} className={`terminal-asset-root-drop${droppable.isOver ? " is-drop-target" : ""}`} data-visible={visible ? "true" : "false"} aria-hidden={!visible}>{droppable.isOver ? "释放以移到根目录" : "拖到这里移出目录"}</div>;
}

export function AssetSidebar({ assets, selectedId, onSelect, onCreate, onRoot, onCollapse, actions }: {
  assets: TerminalAsset[]; selectedId: string | null; onSelect: (asset: TerminalAsset) => void;
  onCreate: AssetCreateAction; onRoot: () => void; onCollapse: () => void; actions: AssetActions;
}) {
  const [search, setSearch] = useState("");
  const [expanded, setExpanded] = useState<string[]>([]);
  const [draggedId, setDraggedId] = useState<string | null>(null);
  const [movingId, setMovingId] = useState<string | null>(null);
  const [locateRevision, setLocateRevision] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const treeRef = useRef<ComponentRef<typeof Tree>>(null);
  const [height, setHeight] = useState(400);
  const data = useMemo(() => {
    const nodes = new Map<string, AssetTreeNode>();
    for (const asset of filteredTreeAssets(assets, search).sort(compareAssets)) nodes.set(asset.id, { key: asset.id, title: asset.input.name, asset, isLeaf: asset.input.target.kind !== "directory", children: [] });
    const roots: AssetTreeNode[] = [];
    for (const node of nodes.values()) { const parent = node.asset.input.parentId ? nodes.get(node.asset.input.parentId) : undefined; if (parent) parent.children.push(node); else roots.push(node); }
    return roots;
  }, [assets, search]);
  const keys = useMemo(() => search.trim() ? filteredTreeAssets(assets, search).filter((asset) => asset.input.target.kind === "directory").map((asset) => asset.id) : expanded, [assets, expanded, search]);
  const movableDirectoryIds = useMemo(() => {
    if (!draggedId) return new Set<string>();
    const dragged = assets.find((asset) => asset.id === draggedId);
    if (!dragged) return new Set<string>();
    const excluded = assetDescendants(assets, draggedId);
    return new Set(assets.filter((asset) => asset.input.target.kind === "directory" && asset.id !== dragged.input.parentId && !excluded.has(asset.id)).map((asset) => asset.id));
  }, [assets, draggedId]);
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const observer = new ResizeObserver(() => { if (container.clientHeight > 0) setHeight(container.clientHeight); });
    observer.observe(container);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (!locateRevision || !selectedId) return;
    const frame = requestAnimationFrame(() => { treeRef.current?.scrollTo({ key: selectedId, align: "auto" }); });
    return () => cancelAnimationFrame(frame);
  }, [locateRevision, selectedId]);
  const locate = () => {
    if (!selectedId) return;
    setSearch(""); setExpanded((value) => [...new Set([...value, ...assetAncestors(assets, selectedId)])]); setLocateRevision((value) => value + 1);
  };
  const draggedAsset = draggedId ? assets.find((asset) => asset.id === draggedId) ?? null : null;
  const dragDisabled = actions.pending || movingId !== null;
  const finishDrag = async ({ active, over }: DragEndEvent) => {
    setDraggedId(null);
    const sourceId = active.data.current?.assetId;
    const dropData = over?.data.current;
    if (typeof sourceId !== "string" || !dropData || (dropData.kind !== "directory" && dropData.kind !== "root")) return;
    if (dropData.parentId !== null && typeof dropData.parentId !== "string") return;
    const asset = assets.find((entry) => entry.id === sourceId);
    const parentId = dropData.parentId;
    if (!asset || !canMoveAsset(assets, sourceId, parentId)) return;
    setMovingId(sourceId);
    try {
      if (await actions.onMove(asset, parentId) && parentId) setExpanded((value) => [...new Set([...value, parentId])]);
    } finally {
      setMovingId(null);
    }
  };
  return <aside className="terminal-asset-sidebar" aria-label="终端资产树">
    <header className="terminal-asset-sidebar__header">
      <button className="terminal-asset-sidebar__title" type="button" onClick={onRoot} title="返回资产列表">终端资产</button>
      <div className="terminal-asset-tools">
        <button className="icon-button" type="button" title="定位到选中项" aria-label="定位到选中项" disabled={!selectedId} onClick={locate}><LocateFixed size={16} /></button>
        <button className="icon-button" type="button" title="全部收缩" aria-label="全部收缩" onClick={() => { setSearch(""); setExpanded([]); }}><Minimize2 size={16} /></button>
        <CreateAssetMenu compact onCreate={onCreate} disabled={actions.pending} />
        <button className="icon-button" type="button" title="折叠终端资产" aria-label="折叠终端资产" onClick={onCollapse}><PanelLeftClose size={16} /></button>
      </div>
    </header>
    <label className="search-field feature-sidebar-search">
      <Search size={16} aria-hidden="true" />
      <input ref={searchRef} aria-label="筛选资产树" value={search} onChange={(event) => setSearch(event.target.value)} placeholder="搜索名称、Host、User" onKeyDown={(event) => { if (event.key === "Escape") setSearch(""); }} />
      {search && <button className="icon-button feature-sidebar-search__clear" type="button" aria-label="清空资产树搜索" title="清空搜索" onClick={() => { setSearch(""); searchRef.current?.focus(); }}><X size={14} /></button>}
    </label>
    <div className="terminal-asset-sidebar__tree" ref={containerRef}>
      <DragDropContext collisionDetection={assetCollisionDetection} measuring={{ droppable: { strategy: MeasuringStrategy.Always } }} onDragStart={({ active }) => { const assetId = active.data.current?.assetId; setDraggedId(typeof assetId === "string" ? assetId : null); }} onDragCancel={() => setDraggedId(null)} onDragEnd={(event) => void finishDrag(event)}>
        <AssetRootDrop visible={Boolean(draggedAsset?.input.parentId)} disabled={dragDisabled} />
        {data.length ? <ConfigProvider theme={{ token: { motion: false, fontSize: 13, fontFamily: "var(--font-sans)", colorText: "var(--foreground)", colorBgContainer: "var(--split-pane-sidebar-background)" }, components: { Tree: { titleHeight: 36, indentSize: 16, nodeHoverBg: "transparent", nodeSelectedBg: "transparent", nodeSelectedColor: "var(--foreground)" } } }}>
          <div className="terminal-asset-tree-context"><Tree<AssetTreeNode> ref={treeRef} treeData={data} height={height} itemHeight={38} virtual blockNode motion={null} switcherIcon={({ expanded: isExpanded }) => <ChevronRight className="terminal-asset-tree-switcher-icon" size={12} data-expanded={isExpanded ? "true" : "false"} aria-hidden="true" />} expandedKeys={keys} selectedKeys={selectedId ? [selectedId] : []} onExpand={(next) => setExpanded(next.map(String))} onSelect={(_, info) => onSelect(info.node.asset)} onRightClick={({ node }) => onSelect(node.asset)} onDoubleClick={(_, node) => actions.onOpen(node.asset)} titleRender={(node) => <AssetTreeTitle node={node} expanded={keys.includes(node.key)} canReceive={movableDirectoryIds.has(node.asset.id)} disabled={dragDisabled} actions={actions} onCreate={onCreate} />} /></div>
        </ConfigProvider> : <p className="terminal-asset-empty">{search ? "没有匹配的资产" : "点击 + 创建第一个资产"}</p>}
      </DragDropContext>
    </div>
  </aside>;
}

const dateFormat = new Intl.DateTimeFormat("zh-CN", { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false });
function formatDate(value: string | null) { return value ? dateFormat.format(new Date(value)) : "—"; }
type SortKey = "name" | "host" | "user" | "createdAt" | "expiresAt";

const assetColumns = {
  name: { label: "名称", width: 22 },
  latency: { label: "延迟", width: 7 },
  host: { label: "Host", width: 17 },
  user: { label: "User", width: 10 },
  createdAt: { label: "创建时间", width: 15 },
  expiresAt: { label: "到期时间", width: 15 },
  notes: { label: "备注", width: 14 },
};
type AssetColumn = keyof typeof assetColumns;
const initialColumns = Object.keys(assetColumns) as AssetColumn[];

function AssetColumnOption({ column, checked, disabled, onToggle, onMove }: {
  column: AssetColumn; checked: boolean; disabled: boolean; onToggle: () => void; onMove: (offset: number) => void;
}) {
  const { label } = assetColumns[column];
  const drag = useSortableDrag({ id: column, preview: { label } });
  return <div ref={drag.setNodeRef} style={drag.style} data-drag-source={drag.dragSource} className="flex items-center">
    <span ref={drag.setActivatorNodeRef} {...drag.listeners}
      onPointerDownCapture={(event) => event.currentTarget.setPointerCapture(event.pointerId)}
      className="cursor-grab touch-none p-1 active:cursor-grabbing" title="拖动调整顺序">
      <GripVertical size={14} />
    </span>
    <DropdownMenuCheckboxItem className="flex-1" checked={checked} disabled={disabled}
      onSelect={(event) => event.preventDefault()} onCheckedChange={onToggle}
      aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown" title="Alt + ↑ / ↓ 调整顺序"
      onKeyDown={(event) => {
        if (!event.altKey || !["ArrowUp", "ArrowDown"].includes(event.key)) return;
        event.preventDefault();
        onMove(event.key === "ArrowUp" ? -1 : 1);
      }}>{label}</DropdownMenuCheckboxItem>
  </div>;
}

export function useAssetColumns() {
  const [order, setOrder] = useState(initialColumns);
  const [hidden, setHidden] = useState<AssetColumn[]>([]);
  return { order, setOrder, hidden, setHidden };
}

export function AssetTable({ preferences, assets, directoryId, selectedId, onSelect, onDirectory, onCreate, actions, error, loading }: {
  preferences: ReturnType<typeof useAssetColumns>;
  assets: TerminalAsset[]; directoryId: string | null; selectedId: string | null;
  onSelect: (asset: TerminalAsset) => void; onDirectory: (id: string | null) => void;
  onCreate: AssetCreateAction; actions: AssetActions; error: string | null; loading: boolean;
}) {
  const [search, setSearch] = useState("");
  const { order, setOrder, hidden, setHidden } = preferences;
  const columns = order.filter((column) => !hidden.includes(column));
  const totalWidth = columns.reduce((sum, column) => sum + assetColumns[column].width, 0);
  const move = (from: number, to: number) => {
    if (from >= 0 && to >= 0 && to < order.length && from !== to) setOrder(arrayMove(order, from, to));
  };
  const [sensitiveFieldsMasked, setSensitiveFieldsMasked] = useState(false);
  const [sort, setSort] = useState<{ key: SortKey; descending: boolean }>({ key: "name", descending: false });
  const listRef = useRef<HTMLElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const latencyOwnerRef = useRef(crypto.randomUUID());
  const latencyWasEnabledRef = useRef(false);
  const [visible, setVisible] = useState(false);
  const hasSshAssets = useMemo(() => assets.some((asset) => asset.input.target.kind === "ssh"), [assets]);
  const latencyEnabled = visible && hasSshAssets && columns.includes("latency");
  const latencyQuery = useQuery({
    queryKey: ["terminal-asset-latencies", latencyOwnerRef.current],
    queryFn: () => commandData(commands.probeTerminalAssetLatencies({ ownerId: latencyOwnerRef.current })),
    enabled: latencyEnabled,
    refetchInterval: latencyEnabled ? 5_000 : false,
    refetchIntervalInBackground: false,
    retry: false,
  });
  const latencyByAssetId = useMemo(
    () => new Map<string, TerminalAssetLatency>((latencyQuery.data ?? []).map((result) => [result.assetId, result])),
    [latencyQuery.data],
  );
  const directory = assets.find((asset) => asset.id === directoryId);
  const ancestors = directory ? assetAncestors(assets, directory.id).map((id) => assets.find((asset) => asset.id === id)).filter((asset): asset is TerminalAsset => Boolean(asset)) : [];
  const rows = useMemo(() => {
    const sortValue = (asset: TerminalAsset) => sort.key === "name" ? asset.input.name : sort.key === "createdAt" ? asset.createdAt : sort.key === "expiresAt" ? asset.input.expiresAt ?? "" : asset.input.target.kind === "ssh" ? sort.key === "host" ? asset.input.target.host : asset.input.target.username : "";
    return assets.filter((asset) => search.trim() ? matchesAsset(asset, search) : asset.input.parentId === directoryId).sort((left, right) => {
      const result = sort.key === "name" ? compareAssets(left, right) : sortValue(left).localeCompare(sortValue(right), "zh-CN", { numeric: true });
      return sort.descending ? -result : result;
    });
  }, [assets, directoryId, search, sort]);
  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => 52, overscan: 8, getItemKey: (index) => rows[index]?.id ?? index });
  const virtualRows = virtualizer.getVirtualItems();
  useEffect(() => {
    const element = listRef.current;
    if (!element || typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => setVisible(entries.some((entry) => entry.isIntersecting)),
      { threshold: 0.01 },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (latencyEnabled) {
      latencyWasEnabledRef.current = true;
      return;
    }
    if (!latencyWasEnabledRef.current) return;
    latencyWasEnabledRef.current = false;
    void commands.cancelTerminalAssetLatencyProbe(latencyOwnerRef.current);
  }, [latencyEnabled]);
  useEffect(() => () => {
    void commands.cancelTerminalAssetLatencyProbe(latencyOwnerRef.current);
  }, []);
  useEffect(() => { scrollRef.current?.scrollTo({ top: 0 }); }, [search, directoryId, sort]);
  const changeSort = (key: SortKey) => setSort((value) => ({ key, descending: value.key === key ? !value.descending : false }));
  const heading = (key: SortKey, label: string) => <TableHead key={key} aria-sort={sort.key === key ? sort.descending ? "descending" : "ascending" : "none"}><button type="button" onClick={() => changeSort(key)}>{label}{sort.key === key ? sort.descending ? <ArrowDown size={12} /> : <ArrowUp size={12} /> : null}</button></TableHead>;
  return <section ref={listRef} className="terminal-asset-list" aria-label="资产列表" onKeyDown={(event) => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") { event.preventDefault(); searchRef.current?.focus(); } }}>
    <header className="terminal-asset-list__toolbar">
      <nav className="terminal-asset-breadcrumbs" aria-label="资产目录"><button type="button" onClick={() => { setSearch(""); onDirectory(null); }}><List size={16} />资产列表</button>{[...ancestors, ...(directory ? [directory] : [])].map((asset) => <span key={asset.id}><ChevronRight size={12} /><button type="button" title={asset.input.name} onClick={() => { setSearch(""); onDirectory(asset.id); }}>{asset.input.name}</button></span>)}</nav>
      <div className="terminal-asset-tools">
        <label className="search-field feature-sidebar-search terminal-asset-search">
          <Search size={16} aria-hidden="true" />
          <input ref={searchRef} aria-label="搜索资产列表" value={search} onChange={(event) => setSearch(event.target.value)} placeholder="名称、Host、User" title="搜索资产列表 (Ctrl+F)" aria-keyshortcuts="Control+f" onKeyDown={(event) => { if (event.key === "Escape") setSearch(""); }} />
          {search && <button className="icon-button feature-sidebar-search__clear" type="button" aria-label="清空资产列表搜索" title="清空搜索" onClick={() => { setSearch(""); searchRef.current?.focus(); }}><X size={14} /></button>}
        </label>
        <button className="icon-button" type="button" title="返回主目录资产列表" aria-label="返回主目录资产列表" disabled={directoryId === null && !search.trim()} onClick={() => { setSearch(""); onDirectory(null); }}><ChevronLeft size={16} aria-hidden="true" /></button>
        <button className="icon-button" type="button" title={sensitiveFieldsMasked ? "显示完整名称和 Host" : "脱敏名称和 Host"} aria-label={sensitiveFieldsMasked ? "显示完整名称和 Host" : "脱敏名称和 Host"} aria-pressed={sensitiveFieldsMasked} onClick={() => setSensitiveFieldsMasked((value) => !value)}>{sensitiveFieldsMasked ? <Eye size={16} /> : <EyeOff size={16} />}</button>
        <button className="icon-button" type="button" title="刷新资产" aria-label="刷新资产" disabled={loading || actions.pending} onClick={actions.onRefresh}><RefreshCw size={16} /></button>
        <CreateAssetMenu compact onCreate={onCreate} disabled={actions.pending} />
        <DropdownMenu>
          <DropdownMenuTrigger asChild><button className="icon-button" type="button" title="调整列" aria-label="调整列"><Columns3 size={16} /></button></DropdownMenuTrigger>
          <DropdownMenuContent align="end" aria-label="调整资产列">
            <DragDropContext keyboard={false} onDragEnd={({ active, over }) => {
              if (over) move(order.findIndex((key) => key === active.id), order.findIndex((key) => key === over.id));
            }}>
              <SortableContext items={order} strategy={verticalListSortingStrategy}>
                {order.map((key, index) => <AssetColumnOption key={key} column={key}
                  checked={!hidden.includes(key)} disabled={columns.length === 1 && columns[0] === key}
                  onToggle={() => setHidden((previous) => previous.includes(key) ? previous.filter((item) => item !== key) : [...previous, key])}
                  onMove={(offset) => move(index, index + offset)} />)}
              </SortableContext>
            </DragDropContext>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </header>
    {error && <div className="terminal-asset-error" role="alert">{error}<button type="button" className="button button--secondary" onClick={actions.onRefresh}>重试</button></div>}
    <div className="terminal-asset-table-scroll" ref={scrollRef} aria-busy={loading}>
      <Table className="terminal-asset-table" aria-label="终端资产表格" aria-rowcount={rows.length + 1}>
        <colgroup>{columns.map((key) => <col key={key} style={{ width: `${assetColumns[key].width / totalWidth * 100}%` }} />)}</colgroup>
        <TableHeader><TableRow>{columns.map((key) => key === "latency" || key === "notes"
          ? <TableHead key={key}>{assetColumns[key].label}</TableHead> : heading(key, assetColumns[key].label))}</TableRow></TableHeader>
        <TableBody>
          {virtualRows[0] && virtualRows[0].start > 0 && <TableRow aria-hidden="true" className="terminal-asset-table-spacer"><TableCell colSpan={columns.length} style={{ height: virtualRows[0].start }} /></TableRow>}
          {virtualRows.map((virtualRow) => {
            const asset = rows[virtualRow.index]; if (!asset) return null;
            const target = asset.input.target;
            const displayedName = sensitiveFieldsMasked ? maskAssetValue(asset.input.name) : asset.input.name;
            const displayedHost = target.kind === "ssh" ? sensitiveFieldsMasked ? maskAssetValue(target.host) : target.host : null;
            const latency = target.kind === "ssh" ? latencyByAssetId.get(asset.id) : undefined;
            return <AssetMenu key={asset.id} asset={asset} actions={actions} onCreate={onCreate}><TableRow className="split-pane-list-item" aria-rowindex={virtualRow.index + 2} aria-selected={asset.id === selectedId} data-state={asset.id === selectedId ? "selected" : undefined} tabIndex={0} onClick={() => onSelect(asset)} onContextMenu={() => onSelect(asset)} onDoubleClick={() => actions.onOpen(asset)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); actions.onOpen(asset); } else if (event.key === " ") { event.preventDefault(); onSelect(asset); } else if (event.key === "F2") { event.preventDefault(); actions.onEdit(asset, true); } }}>
              {columns.map((key) => {
                switch (key) {
                  case "name": return <TableCell key={key}><span className="terminal-asset-name" title={`${displayedName} · ${assetKindLabels[target.kind]}`}><AssetIcon asset={asset} /><span>{displayedName}</span></span></TableCell>;
                  case "latency": return <TableCell key={key}>{target.kind !== "ssh" ? "—" : latency === undefined ? <span className="terminal-asset-latency is-pending" title="正在检测 SSH 端点">…</span> : latency.latencyMs === null ? <span className="terminal-asset-latency is-timeout" title="SSH 端点无法连接">timeout</span> : <span className="terminal-asset-latency is-reachable" title="SSH 端点可连接">{latency.latencyMs} ms</span>}</TableCell>;
                  case "host": return <TableCell key={key} title={target.kind === "ssh" ? `${displayedHost}:${target.port}` : undefined}>{target.kind === "ssh" && displayedHost ? <span className="terminal-asset-host"><span className="terminal-asset-host__value">{displayedHost}</span><CopyButton className="terminal-asset-host__copy" text={target.host} idleLabel="复制主机" doneLabel="已复制" errorLabel="重试复制" aria-label="复制主机" title="复制主机" onClick={(event) => event.stopPropagation()} onDoubleClick={(event) => event.stopPropagation()} /></span> : "—"}</TableCell>;
                  case "user": return <TableCell key={key}>{target.kind === "ssh" ? target.username : "—"}</TableCell>;
                  case "createdAt": return <TableCell key={key}>{formatDate(asset.createdAt)}</TableCell>;
                  case "expiresAt": return <TableCell key={key}>{formatDate(asset.input.expiresAt)}</TableCell>;
                  case "notes": return <TableCell key={key} title={asset.input.notes}>{asset.input.notes || "—"}</TableCell>;
                }
              })}
            </TableRow></AssetMenu>;
          })}
          {virtualRows.length > 0 && <TableRow aria-hidden="true" className="terminal-asset-table-spacer"><TableCell colSpan={columns.length} style={{ height: Math.max(0, virtualizer.getTotalSize() - (virtualRows.at(-1)?.end ?? 0)) }} /></TableRow>}
        </TableBody>
      </Table>
      {rows.length === 0 && <div className="terminal-asset-list__empty"><FolderOpen size={24} /><strong>{loading ? "正在读取资产…" : search ? "没有匹配的资产" : "当前目录还没有资产"}</strong><span>{search ? "试试其他名称、主机或用户名。" : "创建目录、本地终端或 SSH，开始管理你的连接。"}</span>{!search && !loading && <CreateAssetMenu onCreate={onCreate} disabled={actions.pending} />}</div>}
    </div>
  </section>;
}
