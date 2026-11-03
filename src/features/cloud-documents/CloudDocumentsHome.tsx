import { listCloudDocuments } from "./list-request";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useRef, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, MoreHorizontal, Filter } from "lucide-react";
import type { CloudDocumentKind, CloudDocumentMeta, CloudDocumentPage as CloudDocumentListPage } from "../../lib/ipc/bindings";
import { Table, TableHeader, TableBody, TableRow, TableHead, TableCell, Select, SelectTrigger, SelectValue, SelectContent, SelectItem, DropdownMenu, DropdownMenuTrigger, DropdownMenuContent } from "../../components/ui";
import { cloudErrorMessage, CloudDocumentError } from "./ipc";
import { CloudDocumentIcon, documentDisplayName, documentKindLabels, documentDate, documentSize } from "./presentation";

type Props = { search: string; trash: boolean; busy: boolean; version: number; toolbar: ReactNode; onOpen: (meta: CloudDocumentMeta, ancestors?: string[]) => void; onSync: () => void; actions: (meta: CloudDocumentMeta, menu: "context" | "dropdown") => ReactNode };
export function CloudDocumentsHome({ search, trash, busy, version, toolbar, onOpen, onSync, actions }: Props) {
  const [kind, setKind] = useState<CloudDocumentKind | "all">("all");
  const [offset, setOffset] = useState(0);
  const page = useQuery({
    queryKey: ["cloud-documents-home", search, trash, kind, offset, version],
    queryFn: ({ signal }) => listCloudDocuments({ allDocuments: true, kind: kind === "all" ? null : kind, search, deleted: trash, offset, parentId: null, pinnedOnly: false, foldersOnly: false, expandedIds: null, revealId: null }, signal),
    retry: (attempt, error) => error instanceof CloudDocumentError && error.detail.code === "cloud_document.busy" && attempt < 3,
    retryDelay: 250, gcTime: 0, refetchOnWindowFocus: false,
  });
  return <section className="cloud-documents-home" aria-label={trash ? "回收站" : "主页"}>
    <header><h1>{trash ? "回收站" : "主页"}</h1><div className="cloud-documents-home__toolbar">{toolbar}</div></header>
    <div className="cloud-documents-home__filters"><span>我的文档库</span><label><Filter size={15} />
      <Select value={kind} onValueChange={value => { setKind(value as CloudDocumentKind | "all"); setOffset(0); }}><SelectTrigger size="sm" aria-label="按文件类型筛选"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="all">全部类型</SelectItem>{Object.entries(documentKindLabels).filter(([kind]) => kind !== "document" && kind !== "slides").map(([value, label]) => <SelectItem key={value} value={value}>{label}</SelectItem>)}</SelectContent></Select>
    </label></div>
    <CloudHomeTable key={JSON.stringify([search, trash, kind, offset, version])} data={page.data} isPending={page.isPending} error={page.isError ? page.error : null} onRetry={() => void page.refetch()} onSync={onSync} busy={busy} onOpen={onOpen} actions={actions} />
    <div className="cloud-documents__pagination"><button className="icon-button" aria-label="上一页" disabled={!offset || page.isFetching} onClick={() => setOffset(Math.max(0, offset - 100))}><ChevronLeft size={16} /></button><button className="icon-button" aria-label="下一页" disabled={page.data?.nextOffset == null || page.isFetching} onClick={() => setOffset(page.data?.nextOffset ?? offset)}><ChevronRight size={16} /></button></div>
  </section>;
}

function CloudHomeTable({ data, isPending, error, onRetry, onSync, busy, onOpen, actions }: Pick<Props, "busy" | "onOpen" | "onSync" | "actions"> & { data: CloudDocumentListPage | undefined; isPending: boolean; error: unknown; onRetry: () => void }) {
  const scroll = useRef<HTMLDivElement>(null);
  const rows = data?.entries ?? [];
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 52, overscan: 6, getItemKey: index => rows[index]!.id });
  const visible = virtual.getVirtualItems();
  return <div className="cloud-documents-home__table" ref={scroll}><Table><TableHeader><TableRow>
      <TableHead>文件名</TableHead><TableHead>文件类型</TableHead><TableHead>文件大小</TableHead><TableHead>同步状态</TableHead><TableHead>创建时间</TableHead><TableHead>最近访问</TableHead><TableHead aria-label="操作" />
    </TableRow></TableHeader><TableBody>
      {visible.length > 0 && visible[0]!.start > 0 && <tr className="cloud-documents-home__spacer" aria-hidden="true"><td colSpan={7} style={{ height: visible[0]!.start, padding: 0, border: 0 }} /></tr>}
      {visible.map(item => { const meta = rows[item.index]!; const open = () => onOpen(meta, data?.ancestors[meta.id]); return <TableRow key={meta.id} className="cloud-documents-home__data-row" tabIndex={busy ? -1 : 0} data-index={item.index} ref={virtual.measureElement} style={{ height: 52 }}
        onClick={event => { if (!busy && !(event.target instanceof Element && event.target.closest("button, a, [role=button]"))) open(); }}
        onKeyDown={event => { if (!busy && event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); open(); } }}>
        <TableCell><button className="cloud-documents-home__filename" title={data?.paths[meta.id]} disabled={busy} onClick={open}><CloudDocumentIcon kind={meta.kind} name={meta.name} folderColor={meta.folderColor} /><span className="cloud-documents__row-label">{documentDisplayName(meta)}</span></button></TableCell>
        <TableCell>{documentKindLabels[meta.kind]}</TableCell><TableCell>{meta.kind === "folder" ? "—" : documentSize(meta.contentBytes)}</TableCell>
        <TableCell>{data?.activity[meta.id]?.syncedRevision === meta.revision ? "已同步" : "待同步"}</TableCell>
        <TableCell>{documentDate(meta.createdAt)}</TableCell><TableCell>{documentDate(data?.activity[meta.id]?.lastAccessedAt)}</TableCell>
        <TableCell><DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button" aria-label={`${meta.name} 更多`} title="更多" disabled={busy}><MoreHorizontal size={16} /></button></DropdownMenuTrigger><DropdownMenuContent align="end">{actions(meta, "dropdown")}</DropdownMenuContent></DropdownMenu></TableCell>
      </TableRow>; })}
      {visible.length > 0 && virtual.getTotalSize() > visible[visible.length - 1]!.end && <tr className="cloud-documents-home__spacer" aria-hidden="true"><td colSpan={7} style={{ height: virtual.getTotalSize() - visible[visible.length - 1]!.end, padding: 0, border: 0 }} /></tr>}
      {(isPending || error || data?.entries.length === 0) && <TableRow><TableCell colSpan={7}>{isPending ? "正在加载文档…" : error ? <div role="alert">{cloudErrorMessage(error)} <button onClick={onRetry}>重试</button>{error instanceof CloudDocumentError && error.detail.code === "cloud_document.index_failed" && <button disabled={busy} onClick={onSync}>从同步获取</button>}</div> : "没有匹配的文档"}</TableCell></TableRow>}
    </TableBody></Table></div>;
}
