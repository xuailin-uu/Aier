import { SearchField } from "../../components/ui/SearchField";
import { MoreTabs, useTabOverflow } from "../../components/ui/TabOverflow";
import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { lazy, Suspense, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { isTauri } from "@tauri-apps/api/core";
import { Activity, Globe, X, ChevronDown, ChevronRight, Copy, ExternalLink, ListChecks, Pencil, RefreshCw, Trash2 } from "lucide-react";
import { Tabs } from "radix-ui";
import { toast } from "sonner";
import { ConfirmDialog, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger, ToggleGroup, ToggleGroupItem, TextEntryDialog, Table, TableBody, TableCell, TableHead, TableHeader, TableRow, showSaveSuccessToast } from "../../components/ui";
import { commands, type CaptureHistoryEntry, type CaptureHistoryPosition, type HistoryRecordPosition, type CollectionRequestHistoryEntry } from "../../lib/ipc/bindings";
import { CaptureInspector } from "./CaptureInspector";
import { captureData, captureError } from "./api";
import { captureColumns, filterCaptures, initialFilters, stateLabels } from "./model";
import { historyPositionTab, restoreHistory, historyTab, historyTabLimit, historyWorkspaceReducer, historyRows } from "./history-model";
import "../api-collections/collections.css";
import { captureSearchPattern, renderCaptureCells } from "./capture-cells";
import "./history.css";

const CollectionHistoryDetail = lazy(() => import("../api-collections").then(module => ({ default: module.CollectionHistoryDetailView })));
export type ApiHistoryKind = "debug" | "api";
export function ApiHistoryWorkspace({ kind, sidebarSlot, active, onKindChange, restored, onPosition }: {
  restored: CaptureHistoryPosition | null;
  onPosition: (position: CaptureHistoryPosition) => void;
  kind: ApiHistoryKind; sidebarSlot: HTMLElement | null; active: boolean; onKindChange: (kind: ApiHistoryKind) => void }) {
  const client = useQueryClient();
  const [collapsed, setCollapsed] = useState(() => new Set(restored?.collapsed));
  const [workspace, dispatch] = useReducer(historyWorkspaceReducer, restored, restoreHistory);
  const [record, setRecord] = useState(restored?.record ?? null);
  const { strip, visible, hidden } = useTabOverflow(workspace.tabs, workspace.selected, tab => tab.key);
  const selected = workspace.tabs.find(tab => tab.key === workspace.selected);
  const [managing, setManaging] = useState(false);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [renaming, setRenaming] = useState<CaptureHistoryEntry | null>(null);
  const [renameDirty, setRenameDirty] = useState(false);
  useWorkspaceTabDraft("/api", !!renaming && renameDirty, "调试历史名称有未保存的修改。", () => setRenaming(null));
  const [deleting, setDeleting] = useState<string[]>([]);
  const [pending, setPending] = useState(false);
  useWorkspaceTabLease("/api", !!renaming || deleting.length > 0 || managing, "dirty");
  useWorkspaceLease("/api", pending, "pending");
  const scroll = useRef<HTMLDivElement>(null);
  const debug = useQuery({ queryKey: ["api-history", "debug"], queryFn: () => captureData(commands.listCaptureHistory()), enabled: isTauri() && active && kind === "debug", gcTime: 0, retry: false });
  const api = useInfiniteQuery({
    queryKey: ["api-history", "api"],
    queryFn: ({ pageParam }) => captureData(commands.listApiCollectionRequestHistory(pageParam, 50)),
    initialPageParam: 0,
    getNextPageParam: page => page.nextOffset,
    enabled: isTauri() && active && kind === "api", gcTime: 0, retry: false,
  });
  const query = kind === "debug" ? debug : api;
  const apiItems = useMemo(() => api.data?.pages.flatMap(page => page.items) ?? [], [api.data]);
  const rows = useMemo(() => historyRows(kind === "debug" ? debug.data ?? [] : apiItems, collapsed), [kind, debug.data, apiItems, collapsed]);
  const [loadMarker, setLoadMarker] = useState<HTMLDivElement | null>(null);
  const { fetchNextPage, hasNextPage, isFetching, isFetchNextPageError } = api;
  useEffect(() => {
    if (!active || !loadMarker || !scroll.current || !hasNextPage || isFetching || isFetchNextPageError) return;
    const observer = new IntersectionObserver(([entry]) => {
      if (entry?.isIntersecting) void fetchNextPage({ cancelRefetch: false });
    }, { root: scroll.current });
    observer.observe(loadMarker);
    return () => observer.disconnect();
  }, [active, loadMarker, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage]);
  const offset = useRef(restored?.offset ?? 0);
  const previousKind = useRef(kind);
  useLayoutEffect(() => {
    onPosition({
      tabs: workspace.tabs.map(historyPositionTab), selected: workspace.selected, collapsed: [...collapsed],
      record: record && workspace.tabs.some(tab => tab.key === "debug:" + record.id) ? record : null,
      get offset() { return offset.current; },
    });
  }, [workspace, record, collapsed, onPosition]);
  const virtual = useVirtualizer({ enabled: active && !!query.data, initialOffset: () => offset.current, count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 32, overscan: 8, getItemKey: index => rows[index]!.key });
  useLayoutEffect(() => {
    if (previousKind.current === kind) return;
    previousKind.current = kind;
    offset.current = 0;
    setManaging(false);
    setChecked(new Set());
    scroll.current?.scrollTo(0, 0);
  }, [kind]);
  function open(value: CaptureHistoryEntry | CollectionRequestHistoryEntry) {
    const tab = historyTab(value);
    if (workspace.tabs.length >= historyTabLimit && !workspace.tabs.some(item => item.key === tab.key)) { toast.warning(`最多打开 ${historyTabLimit} 个历史标签，请先关闭部分标签。`); return; }
    dispatch({ type: "open", tab });
  }
  function selectTab(key: string) {
    const tab = workspace.tabs.find(tab => tab.key === key);
    if (tab) { dispatch({ type: "select", key }); onKindChange(tab.kind); }
  }
  const pageIds = kind === "debug" ? debug.data?.map(item => item.id) ?? [] : apiItems.map(item => item.entry.id);
  const allChecked = !!pageIds.length && pageIds.every(id => checked.has(id));
  async function refresh() {
    await Promise.all([client.invalidateQueries({ queryKey: ["api-history"] }), client.invalidateQueries({ queryKey: ["api-collections", "history"] }), client.invalidateQueries({ queryKey: ["api-collections", "history-detail"] })]);
  }
  async function rename(name: string) {
    if (!renaming || pending) return;
    setPending(true);
    try {
      await captureData(commands.mutateCaptureHistory({ kind: "rename", id: renaming.id, name }));
      dispatch({ type: "rename", id: renaming.id, name });
      setRenaming(null); await refresh(); showSaveSuccessToast("历史名称已保存");
    } catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  async function remove() {
    if (!deleting.length || pending) return;
    setPending(true);
    try {
      await captureData(kind === "debug" ? commands.mutateCaptureHistory({ kind: "delete", ids: deleting }) : commands.deleteApiCollectionHistory(deleting));
      dispatch({ type: "close", keys: deleting.map(id => `${kind}:${id}`) });
      setChecked(previous => new Set([...previous].filter(id => !deleting.includes(id)))); setDeleting([]);
      await refresh();
    } catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  function check(id: string) { setChecked(previous => { const next = new Set(previous); if (next.has(id)) next.delete(id); else next.add(id); return next; }); }
  function toggleDay(day: string) { setCollapsed(previous => { const next = new Set(previous); if (next.has(day)) next.delete(day); else next.add(day); return next; }); }
  const sidebar = <section className="api-history-sidebar" aria-label={kind === "debug" ? "调试历史" : "接口请求历史"}>
    <div className="api-history-tools">
      <ToggleGroup className="capture-history-switch" type="single" value={kind} aria-label="历史记录类型"
        onValueChange={value => { if (value === "debug" || value === "api") onKindChange(value); }}>
        <ToggleGroupItem value="debug">调试</ToggleGroupItem>
        <ToggleGroupItem value="api">接口</ToggleGroupItem>
      </ToggleGroup>
      <span className="api-history-spacer" />
      <button type="button" className="icon-button" aria-pressed={managing} disabled={pending}
        title={managing ? "完成批量管理" : "批量管理"} aria-label={managing ? "完成批量管理" : "批量管理"}
        onClick={() => { setManaging(value => !value); setChecked(new Set()); }}><ListChecks size={16} /></button>
      <button type="button" className="icon-button" title="刷新历史" aria-label="刷新历史" disabled={!isTauri() || query.isFetching || pending} onClick={() => void refresh()}><RefreshCw size={16} /></button>
    </div>
    {managing && <div className="api-history-tools"><label className="api-history-check"><input type="checkbox" aria-label={kind === "debug" ? "全选调试历史" : "全选已加载接口历史"} ref={input => { if (input) input.indeterminate = checked.size > 0 && !allChecked; }} checked={allChecked} disabled={!pageIds.length || pending} onChange={event => setChecked(new Set(event.target.checked ? pageIds : []))} />{kind === "debug" ? "全选" : "全选已加载"}</label><span className="api-history-spacer" /><button type="button" className="button button--destructive" disabled={!checked.size || pending} onClick={() => setDeleting([...checked])}><Trash2 size={14} />删除 ({checked.size})</button></div>}
    {query.error && !query.data ? <div className="api-history-message" role="alert">{captureError(query.error)}</div> : <div ref={scroll} onScroll={event => { if (active) offset.current = event.currentTarget.scrollTop; }} className="api-history-scroll">
      <div className="api-history-virtual" style={{ height: virtual.getTotalSize() }}>{virtual.getVirtualItems().map(item => {
        const row = rows[item.index]!;
        return <div key={row.key} className="api-history-position" style={{ height: item.size, transform: `translateY(${item.start}px)` }}>
          {row.kind === "date" ? <button type="button" className="api-history-date" aria-expanded={!collapsed.has(row.date)} onClick={() => toggleDay(row.date)}>{collapsed.has(row.date) ? <ChevronRight size={14} /> : <ChevronDown size={14} />}{row.date}</button> : <ContextMenu><ContextMenuTrigger asChild><div className="api-history-item split-pane-list-item" aria-selected={workspace.selected === `${kind}:${row.key}`}>
            {managing && <input type="checkbox" aria-label={`选择 ${row.kind === "debug" ? row.value.name : row.value.url}`} checked={checked.has(row.key)} disabled={pending} onChange={() => check(row.key)} />}
            <button type="button" className="api-history-open" title={row.kind === "api" ? row.value.url : row.value.name} onClick={() => { if (managing) check(row.key); else open(row.value); }}>
              {row.kind === "api" ? <><span className="collection-method" data-method={row.value.entry.method}>{row.value.entry.method}</span><span>{row.value.url}</span></> : <><span>{row.value.name}</span><small>{row.value.count}</small></>}
            </button>
          </div></ContextMenuTrigger><ContextMenuContent>
            {row.kind === "debug" ? <ContextMenuItem disabled={pending} onSelect={() => setRenaming(row.value)}><Pencil size={14} />重命名</ContextMenuItem> : <><ContextMenuItem onSelect={() => open(row.value)}><ExternalLink size={14} />打开</ContextMenuItem><ContextMenuItem onSelect={() => { void navigator.clipboard.writeText(row.value.url).then(() => toast.success("已复制 URL"), () => toast.error("复制 URL 失败")); }}><Copy size={14} />复制 URL</ContextMenuItem></>}
            <ContextMenuItem variant="destructive" disabled={pending} onSelect={() => setDeleting([row.key])}><Trash2 size={14} />删除</ContextMenuItem>
          </ContextMenuContent></ContextMenu>}
        </div>;
      })}</div>
      {kind === "api" && hasNextPage && <div ref={setLoadMarker} className="api-history-load-more">
        {api.isFetchingNextPage && <span role="status">正在加载更多历史…</span>}
        {isFetchNextPageError && <button type="button" className="button button--secondary" onClick={() => void fetchNextPage()}>重试加载历史</button>}
      </div>}
      {!rows.length && <div className="api-history-message">{!isTauri() ? "仅桌面版可查看历史" : query.isPending ? "正在加载…" : "暂无历史记录"}</div>}
    </div>}
  </section>;
  const title = (tab: typeof workspace.tabs[number]) => tab.kind === "debug" ? tab.value.name : `${tab.value.entry.method} ${tab.value.entry.name}`;
  return <div className="api-history-workspace api-collections" hidden={!active}>
    {sidebarSlot && createPortal(sidebar, sidebarSlot)}
    <Tabs.Root className="collection-tabs" value={workspace.selected} onValueChange={selectTab}>
      <div ref={strip} className="terminal-tabs collection-tab-list tab-strip" hidden={!workspace.tabs.length}>
      <Tabs.List className="terminal-tabs__list" aria-label="历史工作标签页">{visible.map(tab => <div className={workspace.selected === tab.key ? "terminal-tab is-active" : "terminal-tab"} key={tab.key}>
        <Tabs.Trigger className="terminal-tab__select" value={tab.key} title={tab.kind === "debug" ? title(tab) : tab.value.url ?? apiItems.find(item => item.entry.id === tab.value.entry.id)?.url ?? title(tab)} aria-label={`${tab.kind === "debug" ? "调试" : "接口"}历史 ${title(tab)}`}>{tab.kind === "debug" ? <Activity size={14} /> : <span className="collection-method" data-method={tab.value.entry.method}>{tab.value.entry.method}</span>}<span>{title(tab)}</span></Tabs.Trigger>
        <button type="button" className="terminal-tab__close" aria-label={`关闭历史 ${title(tab)}`} onClick={() => dispatch({ type: "close", keys: [tab.key] })}><X size={13} /></button>
      </div>)}</Tabs.List>
      <MoreTabs tabs={hidden} getKey={tab => tab.key} label="更多历史标签"
        render={tab => <span>{tab.kind === "api" && tab.value.entry.method + " "}{title(tab)}</span>}
        onSelect={tab => selectTab(tab.key)} />
      </div>
      {selected ? <Tabs.Content className="api-history-content" value={selected.key} key={selected.key} aria-label={selected.kind === "debug" ? "调试历史工作区" : "接口历史工作区"}>
        {active && (selected.kind === "debug" ? <CaptureSessionDetail id={selected.value.id} restored={record?.id === selected.value.id ? record : null} onPosition={setRecord} /> : <Suspense fallback={<div className="loading-state capture-empty" role="status">正在加载历史接口…</div>}><CollectionHistoryDetail collectionId={selected.value.collectionId} id={selected.value.entry.id} /></Suspense>)}
      </Tabs.Content> : <div className="empty-panel capture-empty">{kind === "debug" ? <Activity size={24} aria-hidden="true" /> : <Globe size={24} aria-hidden="true" />}<strong>尚未选择历史记录</strong><p>选择一条历史记录，在标签页中查看调试或接口数据</p></div>}
    </Tabs.Root>
    <TextEntryDialog open={!!renaming} onDirtyChange={setRenameDirty} title="重命名调试历史" label="名称" initialValue={renaming?.name ?? ""} maxLength={120} confirmLabel="保存" pending={pending} onOpenChange={open => { if (!open) setRenaming(null); }} onConfirm={name => void rename(name)} />
    <ConfirmDialog open={!!deleting.length} title="删除历史记录" description={`确定删除 ${deleting.length} 条历史记录？删除后无法恢复。`} confirmLabel="删除" confirmVariant="destructive" pending={pending} onOpenChange={open => { if (!open) setDeleting([]); }} onConfirm={remove} />
  </div>;
}
function CaptureSessionDetail({ id, restored, onPosition }: {
  id: string;
  restored: HistoryRecordPosition | null;
  onPosition: (position: HistoryRecordPosition) => void;
}) {
  const session = useQuery({ queryKey: ["api-history", "debug-session", id], queryFn: () => captureData(commands.getCaptureHistory(id)), gcTime: 0, retry: false });
  const [selected, setSelected] = useState(restored?.selected ?? null);
  const [search, setSearch] = useState(restored?.search ?? "");
  const offset = useRef(restored?.offset ?? 0);
  useLayoutEffect(() => {
    onPosition({ id, selected, search, get offset() { return offset.current; } });
  }, [id, selected, search, onPosition]);
  const [container, setContainer] = useState<HTMLDivElement | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const records = session.data?.records ?? [];
  const selectedRecord = records.find(record => record.summary.id === selected);
  const pattern = useMemo(() => captureSearchPattern(search), [search]);
  const rows = useMemo(() => filterCaptures(session.data?.records.map(record => record.summary) ?? [], { ...initialFilters, search }), [session.data, search]);
  const virtual = useVirtualizer({ enabled: !!session.data, initialOffset: () => offset.current, count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 32, overscan: 10, getItemKey: index => rows[index]!.id });
  return <><div className="api-history-detail-heading"><SearchField
    className="api-history-search" type="search"
    aria-label="搜索历史捕获请求"
    placeholder="搜索 URL、方法、状态码或应用…"
    value={search}
    onValueChange={setSearch}
  /><span>{rows.length} / {records.length} 条请求</span></div>
    {session.error ? <div className="empty-panel capture-empty" role="alert">{captureError(session.error)}</div> : <div className="capture-results" ref={setContainer}><div className="capture-table-scroll" ref={scroll} onScroll={event => { offset.current = event.currentTarget.scrollTop; }}>
      <Table stickyHeader className="capture-table api-history-capture-table" aria-label="历史调试请求列表" aria-rowcount={rows.length + 1}><colgroup><col style={{ width: 26 }} />{captureColumns.map(column => <col key={column.key} style={{ width: column.width }} />)}</colgroup><TableHeader><TableRow><TableHead aria-label="状态" />{captureColumns.map(column => <TableHead key={column.key}>{column.label}</TableHead>)}</TableRow></TableHeader><TableBody>
        {!!virtual.getVirtualItems().length && <TableRow aria-hidden="true"><TableCell colSpan={captureColumns.length + 1} style={{ height: virtual.getVirtualItems()[0]!.start, padding: 0, border: 0 }} /></TableRow>}
        {virtual.getVirtualItems().map(item => { const row = rows[item.index]!; return <TableRow key={row.id} data-capture-row="true" data-highlight={row.highlight} data-stripe={item.index % 2 === 1} aria-selected={selected === row.id} aria-rowindex={item.index + 2} tabIndex={0} onClick={() => setSelected(row.id)} onKeyDown={event => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); setSelected(row.id); } }}><TableCell><span className="capture-row-state" data-state={row.state} title={stateLabels[row.state] ?? row.state}>●</span></TableCell>{renderCaptureCells(row, pattern)}</TableRow>; })}
        {!!virtual.getVirtualItems().length && <TableRow aria-hidden="true"><TableCell colSpan={captureColumns.length + 1} style={{ height: Math.max(0, virtual.getTotalSize() - virtual.getVirtualItems().at(-1)!.end), padding: 0, border: 0 }} /></TableRow>}
      </TableBody></Table>
      {!rows.length && <div className="empty-panel capture-empty">{session.isPending ? "正在加载捕获会话…" : "没有匹配的历史请求"}</div>}
    </div>{selectedRecord && <CaptureInspector id={selectedRecord.summary.id} archivedRecord={selectedRecord} container={container} onClose={() => setSelected(null)} onFavorite={() => undefined} />}</div>}
  </>;
}
