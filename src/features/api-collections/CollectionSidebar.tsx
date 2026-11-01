import { useEffect, useRef, useState } from "react";
import { useQueries, useQuery } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { ConfigProvider, Tree, type TreeDataNode } from "antd";
import { ChevronLeft, ChevronRight, Folder, FolderPlus, FolderTree, Plus, Radio, Send, Settings2 } from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "../../components/ui";
import type { CollectionNode, CollectionNodeKind } from "../../lib/ipc/bindings";
import { collectionKeys, listCollectionPage } from "./api";

type Entry = TreeDataNode & { key: string; record?: CollectionNode; next?: () => void };
type Props = { active: boolean; selected: string | null; onOpen: (node: CollectionNode) => void; onCreate: (parentId: string | null, kind: CollectionNodeKind) => void };

export function CollectionSidebar({ active, selected, onOpen, onCreate }: Props) {
  const [expanded, setExpanded] = useState<string[]>([]);
  const [offsets, setOffsets] = useState<Record<string, number>>({});
  const viewport = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(300);
  const roots = useQuery({ queryKey: collectionKeys.page(null, offsets.root ?? 0), queryFn: () => listCollectionPage(null, offsets.root ?? 0), enabled: active && isTauri(), gcTime: 0, retry: false });
  const children = useQueries({ queries: expanded.map(parentId => ({ queryKey: collectionKeys.page(parentId, offsets[parentId] ?? 0), queryFn: () => listCollectionPage(parentId, offsets[parentId] ?? 0), enabled: active && isTauri(), gcTime: 0, retry: false })) });
  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setHeight(element.clientHeight));
    observer.observe(element);
    setHeight(element.clientHeight);
    return () => observer.disconnect();
  }, []);
  const pages = new Map(expanded.map((id, index) => [id, children[index]?.data]));
  const treeData = (() => {
    const build = (records: CollectionNode[], depth: number): Entry[] => records.map(record => {
      const page = pages.get(record.id);
      const nested = page && depth < 32 ? build(page.items, depth + 1) : [];
      if (page && (offsets[record.id] ?? 0) > 0) nested.unshift({ key: `${record.id}:previous`, isLeaf: true, title: "上一页", next: () => setOffsets(value => ({ ...value, [record.id]: Math.max(0, (value[record.id] ?? 0) - 50) })) });
      if (page?.nextOffset !== null && page?.nextOffset !== undefined) nested.push({ key: `${record.id}:next`, isLeaf: true, title: "下一页", next: () => setOffsets(value => ({ ...value, [record.id]: page.nextOffset ?? 0 })) });
      return { key: record.id, record, isLeaf: record.kind === "http" || record.kind === "websocket", ...(nested.length ? { children: nested } : {}) };
    });
    return build(roots.data?.items ?? [], 0);
  })();
  const failure = roots.error ?? children.find(query => query.error)?.error;
  const renderTitle = (entry: Entry) => {
    const node = entry.record;
    if (!node) return <button type="button" className="collection-page-action" onClick={event => { event.stopPropagation(); entry.next?.(); }}>{entry.title as string}</button>;
    const container = node.kind === "collection" || node.kind === "folder";
    return <ContextMenu><ContextMenuTrigger asChild><span className="collection-tree-title" data-node-id={node.id}>
      {node.kind === "collection" ? <FolderTree size={15} /> : node.kind === "folder" ? <Folder size={15} /> : <span className="collection-method" data-method={node.kind === "websocket" ? "WS" : node.method}>{node.kind === "websocket" ? "WS" : node.method}</span>}
      <span className="collection-tree-name">{node.name}</span>
      {node.kind === "collection" && <button type="button" className="icon-button split-pane-list-action" aria-label={`配置 ${node.name}`} title="集合配置" onClick={event => { event.stopPropagation(); onOpen(node); }}><Settings2 size={14} /></button>}
    </span></ContextMenuTrigger><ContextMenuContent>
      {container ? <>
        <ContextMenuItem onSelect={() => onCreate(node.id, "http")}><Send size={14} />新建 HTTP</ContextMenuItem>
        <ContextMenuItem onSelect={() => onCreate(node.id, "websocket")}><Radio size={14} />新建 WebSocket</ContextMenuItem>
        <ContextMenuItem onSelect={() => onCreate(node.id, "folder")}><FolderPlus size={14} />新建文件夹</ContextMenuItem>
      </> : <ContextMenuItem onSelect={() => onOpen(node)}>打开</ContextMenuItem>}
    </ContextMenuContent></ContextMenu>;
  };
  return <div className="collection-sidebar">
    <div className="collection-sidebar-tools"><span>集合</span><button type="button" className="icon-button" title="新建集合" aria-label="新建集合" disabled={!isTauri()} onClick={() => onCreate(null, "collection")}><Plus size={16} /></button></div>
    <div ref={viewport} className="collection-tree-viewport">
      <ConfigProvider theme={{ token: { motion: false, fontFamily: "var(--font-sans)", colorText: "var(--foreground)", colorBgContainer: "var(--split-pane-sidebar-background)" }, components: { Tree: { titleHeight: 28, indentSize: 16, nodeHoverBg: "var(--split-pane-item-hover)", nodeSelectedBg: "var(--split-pane-item-selected)", nodeSelectedColor: "var(--foreground)" } } }}>
        <Tree<Entry> aria-label="接口集合目录" treeData={treeData} height={height} virtual blockNode itemHeight={28} motion={null} expandedKeys={expanded} selectedKeys={selected ? [selected] : []} titleRender={renderTitle} onExpand={keys => { if (keys.length <= 32) setExpanded(keys.map(String)); }} onSelect={(_, info) => { if (info.node.record) onOpen(info.node.record); else info.node.next?.(); }} switcherIcon={({ expanded: open }) => <ChevronRight size={13} data-expanded={open} className="collection-tree-chevron" />} />
      </ConfigProvider>
      {roots.isPending && active && isTauri() && <p className="collection-empty">正在读取集合…</p>}
      {!roots.isPending && !roots.data?.items.length && !failure && <p className="collection-empty">点击 + 创建集合</p>}
      {failure && <p role="alert" className="collection-empty">无法读取目录，请切换页面后重试。</p>}
    </div>
    {roots.data && roots.data.total > 50 && <div className="collection-pagination"><button type="button" className="icon-button" aria-label="集合上一页" disabled={!offsets.root} onClick={() => setOffsets(value => ({ ...value, root: Math.max(0, (value.root ?? 0) - 50) }))}><ChevronLeft size={14} /></button><span>{(offsets.root ?? 0) + 1} / {roots.data.total}</span><button type="button" className="icon-button" aria-label="集合下一页" disabled={roots.data.nextOffset === null} onClick={() => setOffsets(value => ({ ...value, root: roots.data?.nextOffset ?? 0 }))}><ChevronRight size={14} /></button></div>}
  </div>;
}
