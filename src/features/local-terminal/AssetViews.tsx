import { useEffect, useMemo, useRef, useState, type ComponentRef, type ReactNode } from "react";
import { ConfigProvider, Tree } from "antd";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp, ChevronRight, Copy, Folder, FolderOpen, FolderPlus, List, LocateFixed, Minimize2, Pencil, Plus, RefreshCw, Search, Server, SquareArrowOutUpRight, TerminalSquare, TextCursorInput, Trash2 } from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import type { TerminalAsset } from "../../lib/ipc/bindings";
import { assetAncestors, assetKindLabels, compareAssets, filteredTreeAssets, matchesAsset, type AssetKind } from "./asset-model";

export type AssetActions = {
  onOpen: (asset: TerminalAsset) => void;
  onEdit: (asset: TerminalAsset, renameOnly?: boolean) => void;
  onClone: (asset: TerminalAsset) => void;
  onDelete: (asset: TerminalAsset) => void;
  onRefresh: () => void;
  pending: boolean;
};

export function AssetIcon({ asset, expanded = false }: { asset: TerminalAsset; expanded?: boolean }) {
  const kind = asset.input.target.kind;
  const Icon = kind === "directory" ? expanded ? FolderOpen : Folder : kind === "ssh" ? Server : TerminalSquare;
  return <Icon size={16} className={`terminal-asset-icon terminal-asset-icon--${kind}`} aria-hidden="true" />;
}

function AssetMenu({ asset, actions, children }: { asset: TerminalAsset | null; actions: AssetActions; children: ReactNode }) {
  return <ContextMenu><ContextMenuTrigger asChild>{children}</ContextMenuTrigger><ContextMenuContent>
    <ContextMenuItem disabled={!asset || asset.input.target.kind !== "localTerminal" || actions.pending} onSelect={() => asset && actions.onOpen(asset)} title={asset?.input.target.kind === "ssh" ? "SSH 连接将在下一步接入" : undefined}><SquareArrowOutUpRight size={14} />新标签页打开</ContextMenuItem>
    <ContextMenuItem disabled={!asset || actions.pending} onSelect={() => asset && actions.onEdit(asset)}><Pencil size={14} />编辑</ContextMenuItem>
    <ContextMenuItem disabled={!asset || actions.pending} onSelect={() => asset && actions.onClone(asset)}><Copy size={14} />克隆</ContextMenuItem>
    <ContextMenuItem disabled={!asset || actions.pending} onSelect={() => asset && actions.onEdit(asset, true)}><TextCursorInput size={14} />重命名</ContextMenuItem>
    <ContextMenuItem disabled={actions.pending} onSelect={actions.onRefresh}><RefreshCw size={14} />刷新</ContextMenuItem>
    <ContextMenuSeparator />
    <ContextMenuItem variant="destructive" disabled={!asset || actions.pending} onSelect={() => asset && actions.onDelete(asset)}><Trash2 size={14} />删除</ContextMenuItem>
  </ContextMenuContent></ContextMenu>;
}

export function CreateAssetMenu({ onCreate, disabled = false, compact = false }: { onCreate: (kind: AssetKind) => void; disabled?: boolean; compact?: boolean }) {
  const [open, setOpen] = useState(false);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clear = () => { if (timerRef.current !== null) clearTimeout(timerRef.current); timerRef.current = null; };
  useEffect(() => clear, []);
  const leave = () => { clear(); timerRef.current = setTimeout(() => setOpen(false), 180); };
  return <DropdownMenu open={open} onOpenChange={setOpen} modal={false}>
    <DropdownMenuTrigger asChild><button className={compact ? "icon-button" : "button button--primary"} type="button" title="创建资产" aria-label="创建资产" disabled={disabled} onPointerEnter={(event) => { if (event.pointerType === "mouse" && !disabled) { clear(); setOpen(true); } }} onPointerLeave={leave}><Plus size={16} />{!compact && "创建资产"}</button></DropdownMenuTrigger>
    <DropdownMenuContent align="end" onPointerEnter={clear} onPointerLeave={leave}>
      <DropdownMenuItem onSelect={() => onCreate("directory")}><FolderPlus size={15} />目录</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onCreate("localTerminal")}><TerminalSquare size={15} />本地终端</DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onCreate("ssh")}><Server size={15} />SSH</DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>;
}

type AssetTreeNode = { key: string; title: string; asset: TerminalAsset; isLeaf: boolean; children: AssetTreeNode[] };

export function AssetSidebar({ assets, selectedId, onSelect, onCreate, onRoot, actions }: {
  assets: TerminalAsset[]; selectedId: string | null; onSelect: (asset: TerminalAsset) => void;
  onCreate: (kind: AssetKind) => void; onRoot: () => void; actions: AssetActions;
}) {
  const [searchOpen, setSearchOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [expanded, setExpanded] = useState<string[]>([]);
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
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const observer = new ResizeObserver(() => { if (container.clientHeight > 0) setHeight(container.clientHeight); });
    observer.observe(container);
    return () => observer.disconnect();
  }, []);
  useEffect(() => { if (searchOpen) searchRef.current?.focus(); }, [searchOpen]);
  useEffect(() => {
    if (!locateRevision || !selectedId) return;
    const frame = requestAnimationFrame(() => { treeRef.current?.scrollTo({ key: selectedId, align: "auto" }); });
    return () => cancelAnimationFrame(frame);
  }, [locateRevision, selectedId]);
  const locate = () => {
    if (!selectedId) return;
    setSearch(""); setExpanded((value) => [...new Set([...value, ...assetAncestors(assets, selectedId)])]); setLocateRevision((value) => value + 1);
  };
  return <aside className="terminal-asset-sidebar" aria-label="终端资产树">
    <header className="terminal-asset-sidebar__header"><button className="terminal-asset-sidebar__title" type="button" onClick={onRoot}>资产列表</button><div className="terminal-asset-tools">
      <button className="icon-button" type="button" title="搜索资产" aria-label="搜索资产树" aria-expanded={searchOpen} onClick={() => { setSearchOpen((value) => !value); setSearch(""); }}><Search size={15} /></button>
      <button className="icon-button" type="button" title="定位到选中项" aria-label="定位到选中项" disabled={!selectedId} onClick={locate}><LocateFixed size={15} /></button>
      <button className="icon-button" type="button" title="全部收缩" aria-label="全部收缩" onClick={() => { setSearch(""); setExpanded([]); }}><Minimize2 size={15} /></button>
      <CreateAssetMenu compact onCreate={onCreate} disabled={actions.pending} />
    </div></header>
    {searchOpen && <div className="terminal-asset-sidebar__search"><input ref={searchRef} aria-label="筛选资产树" value={search} onChange={(event) => setSearch(event.target.value)} placeholder="名称、Host、User" onKeyDown={(event) => { if (event.key === "Escape") { setSearch(""); setSearchOpen(false); } }} /></div>}
    <div className="terminal-asset-sidebar__tree" ref={containerRef}>
      {data.length ? <ConfigProvider theme={{ token: { motion: false, fontSize: 13, fontFamily: "var(--font-sans)", colorText: "var(--foreground)", colorBgContainer: "var(--sidebar)" }, components: { Tree: { titleHeight: 32, indentSize: 16, nodeHoverBg: "var(--muted)", nodeSelectedBg: "var(--muted)", nodeSelectedColor: "var(--foreground)" } } }}>
        <div className="terminal-asset-tree-context"><Tree<AssetTreeNode> ref={treeRef} treeData={data} height={height} virtual blockNode motion={null} switcherIcon={({ expanded: isExpanded }) => <ChevronRight className="terminal-asset-tree-switcher-icon" size={14} data-expanded={isExpanded ? "true" : "false"} aria-hidden="true" />} expandedKeys={keys} selectedKeys={selectedId ? [selectedId] : []} onExpand={(next) => setExpanded(next.map(String))} onSelect={(_, info) => onSelect(info.node.asset)} onRightClick={({ node }) => onSelect(node.asset)} onDoubleClick={(_, node) => actions.onOpen(node.asset)} titleRender={(node) => <AssetMenu asset={node.asset} actions={actions}><span className="terminal-asset-tree-title" title={node.asset.input.name}><AssetIcon asset={node.asset} expanded={keys.includes(node.key)} /><span>{node.asset.input.name}</span></span></AssetMenu>} /></div>
      </ConfigProvider> : <p className="terminal-asset-empty">{search ? "没有匹配的资产" : "点击 + 创建第一个资产"}</p>}
    </div>
  </aside>;
}

const dateFormat = new Intl.DateTimeFormat("zh-CN", { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false });
function formatDate(value: string | null) { return value ? dateFormat.format(new Date(value)) : "—"; }
type SortKey = "name" | "host" | "user" | "createdAt" | "expiresAt";

export function AssetTable({ assets, directoryId, selectedId, onSelect, onDirectory, onCreate, actions, error, loading }: {
  assets: TerminalAsset[]; directoryId: string | null; selectedId: string | null;
  onSelect: (asset: TerminalAsset) => void; onDirectory: (id: string | null) => void;
  onCreate: (kind: AssetKind) => void; actions: AssetActions; error: string | null; loading: boolean;
}) {
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<{ key: SortKey; descending: boolean }>({ key: "name", descending: false });
  const scrollRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const directory = assets.find((asset) => asset.id === directoryId);
  const ancestors = directory ? assetAncestors(assets, directory.id).map((id) => assets.find((asset) => asset.id === id)).filter((asset): asset is TerminalAsset => Boolean(asset)) : [];
  const rows = useMemo(() => {
    const sortValue = (asset: TerminalAsset) => sort.key === "name" ? asset.input.name : sort.key === "createdAt" ? asset.createdAt : sort.key === "expiresAt" ? asset.input.expiresAt ?? "" : asset.input.target.kind === "ssh" ? sort.key === "host" ? asset.input.target.host : asset.input.target.username : "";
    return assets.filter((asset) => search.trim() ? matchesAsset(asset, search) : asset.input.parentId === directoryId).sort((left, right) => {
      const result = sort.key === "name" ? compareAssets(left, right) : sortValue(left).localeCompare(sortValue(right), "zh-CN", { numeric: true });
      return sort.descending ? -result : result;
    });
  }, [assets, directoryId, search, sort]);
  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => 36, overscan: 8, getItemKey: (index) => rows[index]?.id ?? index });
  const virtualRows = virtualizer.getVirtualItems();
  useEffect(() => { scrollRef.current?.scrollTo({ top: 0 }); }, [search, directoryId, sort]);
  const changeSort = (key: SortKey) => setSort((value) => ({ key, descending: value.key === key ? !value.descending : false }));
  const heading = (key: SortKey, label: string) => <TableHead aria-sort={sort.key === key ? sort.descending ? "descending" : "ascending" : "none"}><button type="button" onClick={() => changeSort(key)}>{label}{sort.key === key ? sort.descending ? <ArrowDown size={12} /> : <ArrowUp size={12} /> : null}</button></TableHead>;
  return <section className="terminal-asset-list" aria-label="资产列表" onKeyDown={(event) => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") { event.preventDefault(); searchRef.current?.focus(); } }}>
    <header className="terminal-asset-list__toolbar">
      <nav className="terminal-asset-breadcrumbs" aria-label="资产目录"><button type="button" onClick={() => { setSearch(""); onDirectory(null); }}><List size={16} />资产列表</button>{[...ancestors, ...(directory ? [directory] : [])].map((asset) => <span key={asset.id}><ChevronRight size={12} /><button type="button" title={asset.input.name} onClick={() => { setSearch(""); onDirectory(asset.id); }}>{asset.input.name}</button></span>)}</nav>
      <div className="terminal-asset-tools"><label className="terminal-asset-search"><Search size={14} /><input ref={searchRef} aria-label="搜索资产列表" value={search} onChange={(event) => setSearch(event.target.value)} placeholder="名称、Host、User (Ctrl+F)" /></label><button className="icon-button" type="button" title="刷新资产" aria-label="刷新资产" disabled={loading || actions.pending} onClick={actions.onRefresh}><RefreshCw size={16} /></button><CreateAssetMenu onCreate={onCreate} disabled={actions.pending} /><button className="icon-button" type="button" title="添加目录" aria-label="添加目录" disabled={actions.pending} onClick={() => onCreate("directory")}><FolderPlus size={16} /></button></div>
    </header>
    {error && <div className="terminal-asset-error" role="alert">{error}<button type="button" className="button button--secondary" onClick={actions.onRefresh}>重试</button></div>}
    <div className="terminal-asset-table-scroll" ref={scrollRef} aria-busy={loading}>
      <Table className="terminal-asset-table" aria-label="终端资产表格" aria-rowcount={rows.length + 1}>
        <colgroup>{["22%", "7%", "17%", "10%", "15%", "15%", "14%"].map((width, index) => <col key={index} style={{ width }} />)}</colgroup>
        <TableHeader><TableRow>{heading("name", "名称")}<TableHead>延迟</TableHead>{heading("host", "Host")}{heading("user", "User")}{heading("createdAt", "创建时间")}{heading("expiresAt", "到期时间")}<TableHead>备注</TableHead></TableRow></TableHeader>
        <TableBody>
          {virtualRows[0] && virtualRows[0].start > 0 && <TableRow aria-hidden="true" className="terminal-asset-table-spacer"><TableCell colSpan={7} style={{ height: virtualRows[0].start }} /></TableRow>}
          {virtualRows.map((virtualRow) => {
            const asset = rows[virtualRow.index]; if (!asset) return null;
            const target = asset.input.target;
            return <AssetMenu key={asset.id} asset={asset} actions={actions}><TableRow aria-rowindex={virtualRow.index + 2} aria-selected={asset.id === selectedId} data-state={asset.id === selectedId ? "selected" : undefined} tabIndex={0} onClick={() => onSelect(asset)} onContextMenu={() => onSelect(asset)} onDoubleClick={() => actions.onOpen(asset)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); actions.onOpen(asset); } else if (event.key === " ") { event.preventDefault(); onSelect(asset); } else if (event.key === "F2") { event.preventDefault(); actions.onEdit(asset, true); } }}>
              <TableCell><span className="terminal-asset-name" title={`${asset.input.name} · ${assetKindLabels[target.kind]}`}><AssetIcon asset={asset} /><span>{asset.input.name}</span></span></TableCell>
              <TableCell title={target.kind === "ssh" ? "尚未连接" : undefined}>—</TableCell><TableCell title={target.kind === "ssh" ? `${target.host}:${target.port}` : undefined}>{target.kind === "ssh" ? target.host : "—"}</TableCell><TableCell>{target.kind === "ssh" ? target.username : "—"}</TableCell><TableCell>{formatDate(asset.createdAt)}</TableCell><TableCell>{formatDate(asset.input.expiresAt)}</TableCell><TableCell title={asset.input.notes}>{asset.input.notes || "—"}</TableCell>
            </TableRow></AssetMenu>;
          })}
          {virtualRows.length > 0 && <TableRow aria-hidden="true" className="terminal-asset-table-spacer"><TableCell colSpan={7} style={{ height: Math.max(0, virtualizer.getTotalSize() - (virtualRows.at(-1)?.end ?? 0)) }} /></TableRow>}
        </TableBody>
      </Table>
      {rows.length === 0 && <div className="terminal-asset-list__empty"><FolderOpen size={28} /><strong>{loading ? "正在读取资产…" : search ? "没有匹配的资产" : "当前目录还没有资产"}</strong><span>{search ? "试试其他名称、主机或用户名。" : "创建目录、本地终端或 SSH，开始管理你的连接。"}</span>{!search && !loading && <CreateAssetMenu onCreate={onCreate} disabled={actions.pending} />}</div>}
    </div>
  </section>;
}
