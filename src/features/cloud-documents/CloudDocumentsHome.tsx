import { useVirtualScrollPosition } from "../../lib/use-virtual-scroll-position";
import type { CloudHandoff } from "../../lib/ipc/bindings";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useMemo, useRef, useState, type ReactNode } from "react";
import { ChevronLeft, MoreHorizontal, Filter, LoaderCircle } from "lucide-react";
import type { CloudDocumentMeta } from "../../lib/ipc/bindings";
import { PathBreadcrumb, PathBreadcrumbs, Table, TableHeader, TableBody, TableRow, TableHead, TableCell, Select, SelectTrigger, SelectValue, SelectContent, SelectItem, DropdownMenu, DropdownMenuTrigger, DropdownMenuContent } from "../../components/ui";
import { cloudErrorMessage, CloudDocumentError } from "./ipc";
import { CloudDocumentIcon, documentDisplayName, documentTypeLabels, documentFileType, documentDate, documentSize, type CloudFileType } from "./presentation";
import { useCloudDocumentList, useCloudListViewport } from "./use-cloud-document-list";

export type CloudFolderBreadcrumb = Pick<CloudDocumentMeta, "id" | "name">;
type Props = { position: CloudHandoff; search: string; trash: boolean; busy: boolean; version: number; location: readonly CloudFolderBreadcrumb[]; onNavigate: (path: CloudFolderBreadcrumb[]) => void; toolbar: (parentId: string | null) => ReactNode; onOpen: (meta: CloudDocumentMeta, ancestors?: string[]) => void; onSync: () => void; actions: (meta: CloudDocumentMeta, menu: "context" | "dropdown") => ReactNode };
export function CloudDocumentsHome({ position, search, trash, busy, version, location, onNavigate, toolbar, onOpen, onSync, actions }: Props) {
  const [kind, setKind] = useState(position.homeFilter as CloudFileType | "all");
  const parentId = location.at(-1)?.id ?? null;
  const page = useCloudDocumentList("cloud-documents-home", { allDocuments: trash, kind: null, search: "", deleted: trash, parentId, pinnedOnly: false, foldersOnly: false, expandedIds: null, revealId: null }, { version });
  const open = (meta: CloudDocumentMeta, ancestors?: string[]) => meta.kind === "folder" && !trash ? onNavigate([...location, { id: meta.id, name: meta.name }]) : onOpen(meta, ancestors);
  return <section className="ui-list-page cloud-documents-home" aria-label={trash ? "回收站" : "主页"}>
    <header><h1>{trash ? "回收站" : "主页"}</h1><div className="ui-list-toolbar">{toolbar(parentId)}</div></header>
    <div className="cloud-documents-home__filters"><div className="cloud-documents-home__location"><button className="icon-button" type="button" aria-label="返回上一级文件夹" title="返回上一级文件夹" disabled={busy || !location.length} onClick={() => onNavigate(location.slice(0, -1))}><ChevronLeft size={16} /></button><PathBreadcrumbs aria-label="文档库路径"><PathBreadcrumb><button type="button" aria-current={!location.length ? "page" : undefined} disabled={busy} onClick={() => onNavigate([])}>{trash ? "回收站" : "我的文档库"}</button></PathBreadcrumb>{location.map((folder, index) => <PathBreadcrumb key={folder.id} separator><button type="button" title={folder.name} aria-current={index === location.length - 1 ? "page" : undefined} disabled={busy} onClick={() => onNavigate(location.slice(0, index + 1))}>{folder.name}</button></PathBreadcrumb>)}</PathBreadcrumbs></div><label><Filter size={15} />
      <Select value={kind} onValueChange={value => { position.homeFilter = value; position.homeScroll = 0; setKind(value as CloudFileType | "all"); }}><SelectTrigger size="sm" aria-label="按文件类型筛选"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="all">全部类型</SelectItem>{Object.entries(documentTypeLabels).filter(([kind]) => kind !== "document" && kind !== "slides").map(([value, label]) => <SelectItem key={value} value={value}>{label}</SelectItem>)}</SelectContent></Select>
    </label></div>
    <CloudHomeTable position={position} key={JSON.stringify([page.scopeKey, search, kind])} query={page} search={search} kind={kind} onSync={onSync} busy={busy || page.isPlaceholderData} onOpen={open} actions={actions} />
  </section>;
}

function CloudHomeTable({ position, query, search, kind, onSync, busy, onOpen, actions }: Pick<Props, "position" | "busy" | "onOpen" | "onSync" | "actions" | "search"> & { query: ReturnType<typeof useCloudDocumentList>; kind: CloudFileType | "all" }) {
  const scroll = useRef<HTMLDivElement>(null);
  const { data, isPending, error } = query;
  const rows = useMemo(() => data?.entries.filter(meta => (kind === "all" || documentFileType(meta) === kind) && meta.name.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase())) ?? [], [data, search, kind]);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 52, overscan: 6, getItemKey: index => rows[index]!.id });
  const visible = virtual.getVirtualItems();
  const lastIndex = (visible.at(-1)?.index ?? -1) + (data?.entries.length ?? 0) - rows.length;
  useCloudListViewport(query, scroll, lastIndex, 52);
  useVirtualScrollPosition(scroll, !query.isPlaceholderData, rows.length, position.homeScroll, offset => { position.homeScroll = offset; });
  return <div className="ui-list-scroll cloud-documents-home__table" ref={scroll}><Table variant="list"><colgroup><col /><col className="cloud-documents-home__kind-column" /><col className="cloud-documents-home__size-column" /><col className="cloud-documents-home__sync-column" /><col className="cloud-documents-home__date-column" /><col className="cloud-documents-home__date-column" /><col className="cloud-documents-home__actions-column" /></colgroup><TableHeader><TableRow>
      <TableHead>文件名</TableHead><TableHead>文件类型</TableHead><TableHead>文件大小</TableHead><TableHead>同步状态</TableHead><TableHead>创建时间</TableHead><TableHead>最近访问</TableHead><TableHead aria-label="操作" />
    </TableRow></TableHeader><TableBody>
      {visible.length > 0 && visible[0]!.start > 0 && <tr aria-hidden="true"><td colSpan={7} style={{ height: visible[0]!.start }} /></tr>}
      {visible.map(item => { const meta = rows[item.index]!; const open = () => onOpen(meta, data?.ancestors[meta.id]); return <TableRow key={meta.id} className="cloud-documents-home__data-row" tabIndex={busy ? -1 : 0} data-index={item.index} ref={virtual.measureElement} style={{ height: 52 }}
        onClick={event => { if (!busy && event.target instanceof Node && event.currentTarget.contains(event.target) && !(event.target instanceof Element && event.target.closest("button, a, [role=button]"))) open(); }}
        onKeyDown={event => { if (!busy && event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); open(); } }}>
        <TableCell><button className="cloud-documents-home__filename" title={data?.paths[meta.id]} disabled={busy} onClick={open}><CloudDocumentIcon kind={meta.kind} name={meta.name} folderColor={meta.folderColor} /><span className="cloud-documents__row-label">{documentDisplayName(meta)}</span></button></TableCell>
        <TableCell>{documentTypeLabels[documentFileType(meta)]}</TableCell><TableCell>{meta.kind === "folder" ? "—" : documentSize(meta.contentBytes)}</TableCell>
        <TableCell>{data?.activity[meta.id]?.syncedRevision === meta.revision ? "已同步" : "待同步"}</TableCell>
        <TableCell>{documentDate(meta.createdAt)}</TableCell><TableCell>{documentDate(data?.activity[meta.id]?.lastAccessedAt)}</TableCell>
        <TableCell><DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button" aria-label={`${meta.name} 更多`} title="更多" disabled={busy}><MoreHorizontal size={16} /></button></DropdownMenuTrigger><DropdownMenuContent className="cloud-documents__scroll-surface" align="end">{actions(meta, "dropdown")}</DropdownMenuContent></DropdownMenu></TableCell>
      </TableRow>; })}
      {visible.length > 0 && virtual.getTotalSize() > visible[visible.length - 1]!.end && <tr aria-hidden="true"><td colSpan={7} style={{ height: virtual.getTotalSize() - visible[visible.length - 1]!.end }} /></tr>}
      {query.isFetchingNextPage && <TableRow><TableCell colSpan={7}><span role="status" aria-label="正在加载文档"><LoaderCircle className="cloud-documents__loading-icon is-spinning" size={16} aria-hidden="true" /></span></TableCell></TableRow>}
      {(isPending || error || rows.length === 0) && <TableRow><TableCell colSpan={7}>{isPending || (!rows.length && query.hasNextPage && !error) ? "正在加载文档…" : error ? <div role="alert">{cloudErrorMessage(error)} <button onClick={() => void (query.isFetchNextPageError ? query.fetchNextPage() : query.isFetchPreviousPageError ? query.fetchPreviousPage() : query.refetch())}>重试</button>{error instanceof CloudDocumentError && error.detail.code === "cloud_document.index_failed" && <button disabled={busy} onClick={onSync}>从同步获取</button>}</div> : "没有匹配的文档"}</TableCell></TableRow>}
    </TableBody></Table></div>;
}
