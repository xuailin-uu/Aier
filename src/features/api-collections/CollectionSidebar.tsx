import { useCallback, useEffect, useRef, useState, type KeyboardEventHandler, type ReactNode } from "react";
import { useDroppable, type CollisionDetection, type DragMoveEvent } from "@dnd-kit/core";
import { DragDropContext, useDraggableItem } from "../../components/ui/DragDrop";
import { useInfiniteQuery, useQueries, useQuery } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import ConfigProvider from "antd/es/config-provider";
import Tree from "antd/es/tree";
import type { TreeDataNode } from "antd";
import { ChevronLeft, ChevronRight, Copy, Folder, FolderPlus, FolderTree, Link, Pencil, Plus, Radio, Search, Send, Settings2, Trash2 } from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../../components/ui";
import { commands, type CollectionNode, type CollectionNodeKind, type CollectionPlacement } from "../../lib/ipc/bindings";
import { collectionData, collectionError, collectionKeys, listCollectionPage } from "./api";
import { collectionDropPlacement } from "./collection-drop";

type Entry = TreeDataNode & { key: string; record?: CollectionNode; ancestors?: readonly string[]; path?: string; next?: () => void };
type Props = { active: boolean; busy: boolean; selected: string | null; onOpen: (node: CollectionNode) => void; onCreate: (parentId: string | null, kind: CollectionNodeKind) => void; onAction: (node: CollectionNode, action: "rename" | "delete" | "copy" | "copyUrl") => void; onMove: (node: CollectionNode, target: CollectionNode, placement: CollectionPlacement) => void };

type CollectionDrop = { id: string; placement: CollectionPlacement };

function getCollectionDrop({ collisions }: DragMoveEvent): CollectionDrop | null {
  const target = collisions?.[0];
  const placement: unknown = target?.data?.placement;
  if (!target || (placement !== "inside" && placement !== "before" && placement !== "after")) return null;
  return { id: String(target.id), placement };
}

function CollectionDragTitle({ node, ancestors, disabled, placement, children }: {
  node: CollectionNode; ancestors: readonly string[]; disabled: boolean; placement: CollectionPlacement | undefined; children: ReactNode;
}) {
  const canDrag = !disabled && node.kind !== "collection";
  const drag = useDraggableItem({
    id: node.id,
    disabled: !canDrag,
    preview: { label: node.name, icon: node.kind === "folder" ? <Folder size={15} /> : undefined },
  });
  const drop = useDroppable({ id: node.id, data: { ancestors }, disabled });
  const setNodeRef = useCallback((element: HTMLSpanElement | null) => {
    drag.setNodeRef(element);
    drop.setNodeRef(element?.closest<HTMLElement>(".ant-tree-treenode") ?? element);
  }, [drag.setNodeRef, drop.setNodeRef]);

  return <ContextMenuTrigger asChild>
    <span ref={setNodeRef} className="collection-tree-title" data-node-id={node.id} data-draggable={canDrag || undefined}
      data-drag-source={drag.dragSource} data-drop-target={placement}
      onPointerDown={event => {
        if (!(event.target instanceof Element) || event.target.closest("button, input, a")) return;
        drag.listeners?.onPointerDown?.(event);
      }}>
      {children}
    </span>
  </ContextMenuTrigger>;
}

export function CollectionSidebar({ active, busy, selected, onOpen, onCreate, onAction, onMove }: Props) {
  const [expanded, setExpanded] = useState<string[]>([]);
  const [offsets, setOffsets] = useState<Record<string, number>>({});
  const viewport = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(300);
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [query, setQuery] = useState("");
  const [dropTarget, setDropTarget] = useState<CollectionDrop | null>(null);
  const dragEnabled = active && !busy && !query;
  useEffect(() => {
    if (!dragEnabled || dropTarget?.placement !== "inside" || expanded.includes(dropTarget.id) || expanded.length >= 32) return;
    const id = dropTarget.id;
    const timer = window.setTimeout(() => {
      setExpanded(current => current.includes(id) || current.length >= 32 ? current : [...current, id]);
    }, 500);
    return () => window.clearTimeout(timer);
  }, [dragEnabled, dropTarget, expanded]);
  const treeScroll = useRef(0);
  const hadSearch = useRef(false);
  useEffect(() => { const timer = window.setTimeout(() => setQuery(search.trim()), 350); return () => window.clearTimeout(timer); }, [search]);
  useEffect(() => {
    const holder = viewport.current?.querySelector(".ant-tree-list-holder");
    const restore = !query && hadSearch.current;
    hadSearch.current = !!query;
    if (restore) { const frame = requestAnimationFrame(() => { if (holder) holder.scrollTop = treeScroll.current; }); return () => cancelAnimationFrame(frame); }
  }, [query]);
  const roots = useQuery({ queryKey: collectionKeys.page(null, offsets.root ?? 0), queryFn: ({ signal }) => listCollectionPage(null, offsets.root ?? 0, signal), enabled: active && !query && isTauri(), gcTime: 0, retry: false });
  const children = useQueries({ queries: expanded.map(parentId => ({ queryKey: collectionKeys.page(parentId, offsets[parentId] ?? 0), queryFn: ({ signal }: { signal: AbortSignal }) => listCollectionPage(parentId, offsets[parentId] ?? 0, signal), enabled: active && !query && isTauri(), gcTime: 0, retry: false })) });
  useEffect(() => {
    const missing = expanded.filter((_, index) => { const failure: unknown = children[index]?.error; return failure && typeof failure === "object" && "code" in failure && failure.code === "collection.not_found"; });
    if (missing.length) { setExpanded(value => value.filter(id => !missing.includes(id))); setOffsets(value => Object.fromEntries(Object.entries(value).filter(([id]) => !missing.includes(id)))); }
  }, [children, expanded]);
  const matches = useInfiniteQuery({ queryKey: [...collectionKeys.all, "search", query], initialPageParam: null as string | null, queryFn: ({ pageParam }) => collectionData(commands.searchApiCollectionNodes({ query, cursor: pageParam })), getNextPageParam: page => page.nextCursor ?? undefined, maxPages: 10, enabled: active && !!query && isTauri(), gcTime: 0, retry: false });
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setHeight(element.clientHeight));
    observer.observe(element);
    setHeight(element.clientHeight);
    return () => observer.disconnect();
  }, []);
  const pages = new Map(expanded.map((id, index) => [id, children[index]?.data]));
  const browseData = (() => {
    const build = (records: CollectionNode[], ancestors: readonly string[]): Entry[] => records.map(record => {
      const page = pages.get(record.id);
      const nested = page && ancestors.length < 32 ? build(page.items, [...ancestors, record.id]) : [];
      if (page && (offsets[record.id] ?? 0) > 0) nested.unshift({ key: `${record.id}:previous`, isLeaf: true, title: "上一页", next: () => setOffsets(value => ({ ...value, [record.id]: Math.max(0, (value[record.id] ?? 0) - 50) })) });
      if (page?.nextOffset !== null && page?.nextOffset !== undefined) nested.push({ key: `${record.id}:next`, isLeaf: true, title: "下一页", next: () => setOffsets(value => ({ ...value, [record.id]: page.nextOffset ?? 0 })) });
      return { key: record.id, record, ancestors, isLeaf: record.kind === "http" || record.kind === "websocket", ...(nested.length ? { children: nested } : {}) };
    });
    return build(roots.data?.items ?? [], []);
  })();
  const treeData: Entry[] = query ? matches.data?.pages.flatMap(page => page.items.map(item => ({ key: item.node.id, record: item.node, isLeaf: true, path: item.ancestors.map(node => node.name).join(" / ") }))) ?? [] : browseData;
  const records = [ ...(roots.data?.items ?? []), ...[...pages.values()].flatMap(page => page?.items ?? []) ];
  const nodeById = new Map(records.map(node => [node.id, node]));
  const findDrop: CollisionDetection = ({ active, pointerCoordinates, droppableContainers }) => {
    if (!dragEnabled || !pointerCoordinates) return [];
    const source = nodeById.get(String(active.id));
    const element = viewport.current?.ownerDocument.elementFromPoint(pointerCoordinates.x, pointerCoordinates.y);
    const row = element?.closest<HTMLElement>(".ant-tree-treenode");
    if (!source || !row || !viewport.current?.contains(row)) return [];
    const id = row.querySelector<HTMLElement>(".collection-tree-title")?.dataset.nodeId;
    const entry = id ? droppableContainers.find(container => container.id === id && !container.disabled)?.data.current : null;
    const target = id && nodeById.get(id);
    if (!id || !entry || !target) return [];
    const bounds = row.getBoundingClientRect();
    if (bounds.height <= 0) return [];
    const ancestors: unknown = entry.ancestors;
    if (!Array.isArray(ancestors)) return [];
    const placement = collectionDropPlacement(source, target, ancestors, (pointerCoordinates.y - bounds.top) / bounds.height);
    return placement ? [{ id, data: { placement } }] : [];
  };
  const trackDrop = (event: DragMoveEvent) => {
    const next = getCollectionDrop(event);
    setDropTarget(current => current?.id === next?.id && current?.placement === next?.placement ? current : next);
  };
  const clearDrag = () => setDropTarget(null);
  const failure = query ? matches.error : roots.error ?? children.find(query => query.error)?.error;
  const renderTitle = (entry: Entry) => {
    const node = entry.record;
    if (!node) return <button type="button" className="collection-page-action" onClick={event => { event.stopPropagation(); entry.next?.(); }}>{entry.title as string}</button>;
    const container = node.kind === "collection" || node.kind === "folder";
    return <ContextMenu><CollectionDragTitle node={node} ancestors={entry.ancestors ?? []} disabled={!dragEnabled}
      placement={dragEnabled && dropTarget?.id === node.id ? dropTarget.placement : undefined}>
      {node.kind === "collection" ? <FolderTree size={15} /> : node.kind === "folder" ? <Folder size={15} /> : <span className="collection-method" data-method={node.kind === "websocket" ? "WS" : node.method}>{node.kind === "websocket" ? "WS" : node.method}</span>}
      <span className="collection-tree-name" title={entry.path ? `${entry.path} / ${node.name}` : node.name}>{node.name}{entry.path && <small className="collection-search-path">{entry.path}</small>}</span>
      {container && <DropdownMenu modal={false}><DropdownMenuTrigger asChild><button type="button" className="icon-button split-pane-list-action" aria-label={`在 ${node.name} 中新建`} title="新建接口或文件夹" disabled={busy} onClick={event => event.stopPropagation()}><Plus size={14} /></button></DropdownMenuTrigger><DropdownMenuContent align="start" onClick={event => event.stopPropagation()}><DropdownMenuItem disabled={busy} onSelect={() => onCreate(node.id, "http")}><Send size={14} />新建 HTTP</DropdownMenuItem><DropdownMenuItem disabled={busy} onSelect={() => onCreate(node.id, "websocket")}><Radio size={14} />新建 WebSocket</DropdownMenuItem><DropdownMenuItem disabled={busy} onSelect={() => onCreate(node.id, "folder")}><FolderPlus size={14} />新建文件夹</DropdownMenuItem></DropdownMenuContent></DropdownMenu>}
      {node.kind === "collection" && <button type="button" className="icon-button split-pane-list-action" aria-label={`配置 ${node.name}`} title="集合配置" onClick={event => { event.stopPropagation(); onOpen(node); }}><Settings2 size={14} /></button>}
    </CollectionDragTitle><ContextMenuContent onClick={event => event.stopPropagation()}>
      {container ? <>
        <ContextMenuItem disabled={busy} onSelect={() => onCreate(node.id, "http")}><Send size={14} />新建 HTTP</ContextMenuItem>
        <ContextMenuItem disabled={busy} onSelect={() => onCreate(node.id, "websocket")}><Radio size={14} />新建 WebSocket</ContextMenuItem>
        <ContextMenuItem disabled={busy} onSelect={() => onCreate(node.id, "folder")}><FolderPlus size={14} />新建文件夹</ContextMenuItem>
      </> : <><ContextMenuItem onSelect={() => onOpen(node)}>打开</ContextMenuItem><ContextMenuItem disabled={busy} onSelect={() => onAction(node, "copy")}><Copy size={14} />复制</ContextMenuItem><ContextMenuItem onSelect={() => onAction(node, "copyUrl")}><Link size={14} />复制 URL</ContextMenuItem></>}
      <ContextMenuItem disabled={busy} onSelect={() => onAction(node, "rename")}><Pencil size={14} />重命名</ContextMenuItem>
      <ContextMenuItem variant="destructive" disabled={busy} onSelect={() => onAction(node, "delete")}><Trash2 size={14} />删除</ContextMenuItem>
    </ContextMenuContent></ContextMenu>;
  };
  const handleTreeKeyDown: KeyboardEventHandler<HTMLDivElement> = event => {
    const title = viewport.current?.querySelector<HTMLElement>(".ant-tree-treenode-active .collection-tree-title") ?? viewport.current?.querySelector<HTMLElement>(".ant-tree-node-selected .collection-tree-title");
    if (!title) return;
    if (event.key === "ContextMenu" || event.shiftKey && event.key === "F10") { event.preventDefault(); event.stopPropagation(); const bounds = title.getBoundingClientRect(); title.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: bounds.left, clientY: bounds.bottom })); return; }
    if (!event.altKey || query || busy || !["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(event.key)) return;
    event.preventDefault(); event.stopPropagation();
    const source = records.find(node => node.id === title.dataset.nodeId);
    if (!source || source.kind === "collection") return;
    const siblings = records.filter(node => node.parentId === source.parentId).sort((a,b) => a.position-b.position || a.id.localeCompare(b.id));
    const index = siblings.findIndex(node => node.id === source.id);
    const parent = records.find(node => node.id === source.parentId);
    if (event.key === "ArrowLeft" && parent?.kind === "folder") onMove(source, parent, "after");
    else { const target = siblings[index + (event.key === "ArrowDown" ? 1 : -1)]; if (target && event.key !== "ArrowLeft" && (event.key !== "ArrowRight" || target.kind === "folder")) onMove(source, target, event.key === "ArrowRight" ? "inside" : event.key === "ArrowDown" ? "after" : "before"); }

  };
  return <div className="collection-sidebar" data-search={!!query}>
    <div className="collection-sidebar-tools"><label className="search-field"><Search size={16} aria-hidden="true" /><input type="search" value={search} maxLength={256} aria-label="搜索集合名称或 URL" placeholder="搜索名称或 URL" onChange={event => { if (!search && event.target.value) treeScroll.current = viewport.current?.querySelector(".ant-tree-list-holder")?.scrollTop ?? 0; setSearch(event.target.value); }} onKeyDown={event => { if (event.key === "Escape") setSearch(""); }} /></label><button type="button" className="icon-button" title="新建集合" aria-label="新建集合" disabled={!isTauri() || busy} onClick={() => onCreate(null, "collection")}><Plus size={16} /></button></div>
    <div ref={viewport} onKeyDownCapture={handleTreeKeyDown} className="collection-tree-viewport" title="可拖拽移动；Alt+↑/↓ 调整同级顺序，Alt+←/→ 移出/移入目录">
      <DragDropContext keyboard={false} collisionDetection={findDrop} accessibility={{ screenReaderInstructions: { draggable: "可用 Alt 和方向键移动接口集合中的项目。" } }}
        onDragMove={trackDrop} onDragOver={trackDrop} onDragCancel={clearDrag}
        onDragEnd={event => {
          clearDrag();
          const drop = getCollectionDrop(event);
          if (!dragEnabled || !drop) return;
          const source = nodeById.get(String(event.active.id));
          const target = nodeById.get(drop.id);
          if (source && target) onMove(source, target, drop.placement);
        }}>
        <ConfigProvider theme={{ token: { motion: false, fontFamily: "var(--font-sans)", colorText: "var(--foreground)", colorBgContainer: "var(--split-pane-sidebar-background)" }, components: { Tree: { titleHeight: 28, indentSize: 16, nodeHoverBg: "var(--split-pane-item-hover)", nodeSelectedBg: "var(--split-pane-item-selected)", nodeSelectedColor: "var(--foreground)" } } }}>
          <Tree<Entry> activeKey={focusKey} onActiveChange={key => setFocusKey(key == null ? null : String(key))} aria-label="接口集合目录" treeData={treeData} height={height} virtual blockNode itemHeight={query ? 44 : 28} motion={null} expandedKeys={query ? [] : expanded} selectedKeys={selected ? [selected] : []} titleRender={renderTitle} onExpand={keys => { if (keys.length <= 32) setExpanded(keys.map(String)); }} onSelect={(_, info) => { setFocusKey(String(info.node.key)); if (info.node.record) onOpen(info.node.record); else info.node.next?.(); }} switcherIcon={({ expanded: open }) => <ChevronRight size={13} data-expanded={open} className="collection-tree-chevron" />}
          />
        </ConfigProvider>
      </DragDropContext>
      {(query ? matches.isPending : roots.isPending) && active && isTauri() && <p className="collection-empty">正在读取集合…</p>}
      {!query && !roots.isPending && !roots.data?.items.length && !failure && <p className="collection-empty">点击 + 创建集合</p>}
      {query && !matches.isPending && !treeData.length && !failure && <p className="collection-empty">{matches.hasNextPage ? "当前范围未匹配，请继续搜索。" : matches.data?.pageParams[0] ? "当前显示范围没有匹配，可清空后重新搜索。" : "没有匹配的名称或 URL。"}</p>}
      {failure && <p role="alert" className="collection-empty">{collectionError(failure)}<button type="button" className="collection-page-action" onClick={() => void (query ? matches.refetch() : roots.refetch())}>重试</button></p>}
    </div>
    {query && matches.hasNextPage && <div className="collection-pagination"><span>分段显示，最多保留 500 项</span><button type="button" className="collection-page-action" disabled={matches.isFetchingNextPage} onClick={() => void matches.fetchNextPage()}>{matches.isFetchingNextPage ? "搜索中…" : "继续搜索"}</button></div>}
    {!query && roots.data && roots.data.total > 50 && <div className="collection-pagination"><button type="button" className="icon-button" aria-label="集合上一页" disabled={!offsets.root} onClick={() => setOffsets(value => ({ ...value, root: Math.max(0, (value.root ?? 0) - 50) }))}><ChevronLeft size={14} /></button><span>{(offsets.root ?? 0) + 1} / {roots.data.total}</span><button type="button" className="icon-button" aria-label="集合下一页" disabled={roots.data.nextOffset === null} onClick={() => setOffsets(value => ({ ...value, root: roots.data?.nextOffset ?? 0 }))}><ChevronRight size={14} /></button></div>}
  </div>;
}
