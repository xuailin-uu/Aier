import { SearchField } from "../../components/ui/SearchField";
import { readPageMetadata, usePageMetadata, useWorkspaceLease, useWorkspaceTabLease, useWorkspaceActivity } from "../../lib/workspace-resources";
import { hasDragDistance } from "../../lib/drag-input";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { isTauri } from "@tauri-apps/api/core";
import { Collapsible, ToggleGroup } from "radix-ui";
import { History, Activity, ChevronRight, Folder, FolderOpen, Plus, Globe, Pause, Play, RefreshCw, Search, Settings2, Square, Star, Trash2, ChevronDown, X, Copy, ExternalLink, RotateCw, Paintbrush, ListChecks } from "lucide-react";
import { toast } from "sonner";
import { ContextMenu, ContextMenuTrigger, ContextMenuContent, ContextMenuCheckboxItem, ContextMenuItem, ContextMenuSub, ContextMenuSubTrigger, ContextMenuSubContent, ContextMenuSeparator, DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuCheckboxItem, DropdownMenuItem, Popover, PopoverTrigger, PopoverContent, ResizableHandle, ResizablePanel, ResizablePanelGroup, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CaptureStatus, type CaptureViewHandoff, type CaptureMutationRequest, type CaptureReplayOptions } from "../../lib/ipc/bindings";
const CaptureReplayDialog = lazy(() => import("./CaptureReplayDialog").then(module => ({ default: module.CaptureReplayDialog })));
const CaptureInspector = lazy(() => import("./CaptureInspector").then(module => ({ default: module.CaptureInspector })));
const CaptureSettings = lazy(() => import("./CaptureSettings").then(module => ({ default: module.CaptureSettings })));
import { captureData, captureError, connectCapture } from "./api";
import { copyCaptureRows, captureSelectionRange, matchingCaptureIds, type CaptureCopyKind, captureColumns as columns, captureColumnLayout, captureAddresses, captureScope, filterCaptures, initialFilters, stateLabels, serverIp, type CaptureFilters } from "./model";
import "./capture.css";
import { captureSearchPattern, renderCaptureCells } from "./capture-cells";
import "./history.css";

const ApiHistoryWorkspace = lazy(() => import("./ApiHistoryWorkspace").then(module => ({ default: module.ApiHistoryWorkspace })));
const ApiCollectionsWorkspace = lazy(() => import("../api-collections").then(module => ({ default: module.ApiCollectionsWorkspace })));

import { menuColorOptions, highlightMenuColor } from "../../lib/menu-colors";

const filterGroups = [
  { key: "transport", label: "传输类型", values: [["http", "HTTP"], ["https", "HTTPS"], ["websocket", "WebSocket"], ["sse", "SSE"]] },
  { key: "protocol", label: "HTTP 版本", values: [["HTTP/1", "HTTP1"], ["HTTP/2", "HTTP2"]] },
  { key: "status", label: "状态码范围", values: [["1", "1xx"], ["2", "2xx"], ["3", "3xx"], ["4", "4xx"], ["5", "5xx"]] },
  { key: "content", label: "内容类型", values: [["json", "JSON"], ["xml", "XML"], ["text", "文本"], ["html", "HTML"], ["image", "图片"], ["media", "媒体"], ["binary", "二进制"]] },
] as const;
type CaptureWorkspace = "debug" | "favorites" | "collections";
type ColumnKey = typeof columns[number]["key"];
type FacetKey = "methods" | "statuses" | "servers" | "applications";
const resourceOptions = [["css", "CSS"], ["js", "JS"]] as const;

type DragSelection = { pointerId: number; anchor: number; start: number; ids: number[]; base: Set<number>; x: number; y: number; startX: number; startY: number; moved: boolean; modifier: boolean; dismissed: boolean };
const emptyStatus: CaptureStatus = { running: false, paused: false, systemProxy: false, error: null, address: "", count: 0, evicted: 0, revision: 0 };
export function ApiCapturePage() {
  const client = useQueryClient();
  const visible = useWorkspaceActivity();
  const [position] = useState(() => readPageMetadata<CaptureViewHandoff | null>("/api", "position", null));
  const [settingsOpened, setSettingsOpened] = useState(position?.page === "settings");
  const [page, setPage] = useState<CaptureWorkspace | "settings" | "history">(position?.page ?? "debug");
  const [navigationBranch, setNavigationBranch] = useState<"collections" | null>(page === "collections" ? page : null);
  const historyNavigation = page === "history";
  const favorites = page === "favorites";
  const captureVisible = page === "debug" || favorites;
  const previous = position?.previous ?? page;
  const previousWorkspace = useRef<CaptureWorkspace>(previous === "favorites" || previous === "collections" ? previous : "debug");
  const [history, setHistory] = useState(position?.history ?? null);
  const [historyOpened, setHistoryOpened] = useState(page === "history");
  const [historyKind, setHistoryKind] = useState<"debug" | "api">(position?.historyKind ?? "api");
  const [historySidebar, setHistorySidebar] = useState<HTMLDivElement | null>(null);
  const [collections, setCollections] = useState(position?.collections ?? null);
  const [collectionsOpened, setCollectionsOpened] = useState(page === "collections");
  const [collectionSearch, setCollectionSearch] = useState(collections?.search ?? "");
  const [newCollectionId, setNewCollectionId] = useState<string | null>(null);
  const [collectionBusy, setCollectionBusy] = useState(false);
  const collectionsExpanded = navigationBranch === "collections";
  const [collectionSidebar, setCollectionSidebar] = useState<HTMLDivElement | null>(null);
  const [ip, setIp] = useState(position?.ip ?? "");
  const [systemProxy, setSystemProxy] = useState(position?.systemProxy ?? true);
  const [port, setPort] = useState(position?.port ?? "9000");
  const [searchOpen, setSearchOpen] = useState(position?.searchOpen ?? false);
  const debugFilters = useState<CaptureFilters>(position?.debugFilters ?? initialFilters);
  const favoriteFilters = useState<CaptureFilters>(position?.favoriteFilters ?? initialFilters);
  const [filters, setFilters] = favorites ? favoriteFilters : debugFilters;
  const [checked, setChecked] = useState(() => new Set(position?.checked ?? []));
  const [contextId, setContextId] = useState<number | null>(null);
  const anchor = useRef<number | null>(null);
  const drag = useRef<DragSelection | null>(null);
  const dismissDetailPointer = useRef<number | null>(null);
  const dragFrame = useRef<number | null>(null);
  const [selected, setSelected] = useState<number | null>(position?.selected ?? null);
  const [customReplayIds, setCustomReplayIds] = useState<number[] | null>(null);
  const openingReplay = useRef(false);
  const [replaying, setReplaying] = useState(false);
  const [pending, setPending] = useState(false);
  const [connected, setConnected] = useState(false);
  const [connectionEpoch, setConnectionEpoch] = useState(0);
  const [container, setContainer] = useState<HTMLElement | null>(null);
  const [columnWidths, setColumnWidths] = useState<Partial<Record<ColumnKey, number>>>(position?.widths ?? {});
  const columnHeaders = useRef(new Map<ColumnKey, HTMLDivElement>());
  const viewport = useRef<HTMLDivElement>(null);
  const [tableViewportWidth, setTableViewportWidth] = useState(0);
  const layout = useMemo(() => captureColumnLayout(tableViewportWidth, columnWidths), [columnWidths, tableViewportWidth]);
  const effectiveWidths = layout.widths;
  const tableColumnCount = columns.length + 1 + (layout.trailingWidth > 0 ? 1 : 0);
  const expectedWidths = useRef(effectiveWidths);
  expectedWidths.current = effectiveWidths;
  const columnWidth = (column: typeof columns[number]) => effectiveWidths[column.key];
  useEffect(() => {
    const scroll = viewport.current;
    if (!scroll || !visible) return;
    const observer = new ResizeObserver(() => setTableViewportWidth(scroll.clientWidth));
    observer.observe(scroll);
    setTableViewportWidth(scroll.clientWidth);
    return () => observer.disconnect();
  }, [page, visible]);
  // Ignore our own responsive layout changes; retain only native user resizes.
  // The native box excludes the 2px inset and 1px header divider.
  useEffect(() => {
    if (!visible) return;
    const observer = new ResizeObserver(entries => {
      setColumnWidths(previous => {
        let next = previous;
        for (const entry of entries) {
          const key = entry.target.getAttribute("data-column") as ColumnKey;
          if (entry.contentRect.width <= 0) continue;
          const width = Math.max(48, Math.min(1200, Math.round(entry.contentRect.width + 3)));
          if (width !== expectedWidths.current[key]) {
            if (next === previous) next = { ...expectedWidths.current, ...previous };
            next[key] = width;
          }
        }
        return next;
      });
    });
    for (const header of columnHeaders.current.values()) observer.observe(header);
    return () => observer.disconnect();
  }, [page, visible]);
  const revision = useRef(-1);
  const lastError = useRef<string | null>(null);
  const list = useQuery({ queryKey: ["api-capture", "list"], queryFn: () => captureData(commands.listApiCaptures()), enabled: isTauri() && visible && captureVisible && connected, retry: false, gcTime: 0 });
  const statusQuery = useQuery<CaptureStatus>({ queryKey: ["api-capture", "status"], queryFn: () => emptyStatus, enabled: false, initialData: emptyStatus, gcTime: 0 });
  const status = statusQuery.data;
  useWorkspaceLease("/api", pending || replaying || collectionBusy, "pending");
  useWorkspaceTabLease("/api", customReplayIds !== null, "dirty");
  useWorkspaceTabLease("/api", !!newCollectionId);
  const interfaces = useQuery({ queryKey: ["capture-interfaces"], queryFn: () => captureData(commands.getNetworkSnapshot()), enabled: isTauri() && visible && captureVisible && !status.running, staleTime: 60_000, retry: false });
  const addresses = useMemo(() => captureAddresses(interfaces.data?.adapters ?? []), [interfaces.data]);
  useEffect(() => { if (!status.running && addresses.length && !addresses.some(address => address.ip === ip)) setIp(addresses[0]!.ip); }, [addresses, ip, status.running]);
  useEffect(() => {
    if (!isTauri() || !visible) {
      setConnected(false);
      return;
    }
    revision.current = -1;
    return connectCapture(async notice => {
      if (notice.status.error && notice.status.error !== lastError.current) toast.error(notice.status.error);
      lastError.current = notice.status.error;
      if (notice.status.running) {
        const [address, listeningPort] = notice.status.address.split(":");
        if (address && listeningPort) {
          setIp(address);
          setPort(listeningPort);
        }
        setSystemProxy(notice.status.systemProxy);
      }
      setConnected(true); client.setQueryData(["api-capture", "status"], notice.status);
      if (revision.current !== notice.status.revision) {
        revision.current = notice.status.revision;
        await Promise.all([client.invalidateQueries({ queryKey: ["api-capture", "list"] }), client.invalidateQueries({ queryKey: ["api-capture", "detail"] })]);
      }
    }, error => { setConnected(false); toast.error(captureError(error)); });
  }, [client, connectionEpoch, visible]);
  const pattern = useMemo(() => captureSearchPattern(filters.search), [filters.search]);
  const captures = useMemo(() => captureScope(list.data ?? [], favorites), [list.data, favorites]);
  const rows = useMemo(() => filterCaptures(captures, filters), [captures, filters]);
  const facets = useMemo(() => {
    const values = (items: string[]) => [...new Set(items)].sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
    return {
      methods: values([...captures.map(row => row.method), ...filters.methods]),
      statuses: values([...captures.map(row => row.status === null ? "pending" : String(row.status)), ...filters.statuses]),
      servers: values([...captures.map(row => serverIp(row.serverAddress)), ...filters.servers]).filter(Boolean),
      applications: values([...captures.map(row => row.application ?? "unknown"), ...filters.applications]),
    };
  }, [captures, filters.methods, filters.statuses, filters.servers, filters.applications]);
  function toggleFacet(key: FacetKey, value: string, checked: boolean) {
    setFilters(previous => ({ ...previous, [key]: checked ? [...new Set([...previous[key], value])] : previous[key].filter(item => item !== value) }));
  }
  function facetMenu(key: FacetKey, label: string) {
    return <DropdownMenu modal={false}><DropdownMenuTrigger asChild><button type="button" className="capture-column-filter" aria-label={`筛选${label}`} data-filtered={filters[key].length > 0}>{label}<ChevronDown size={12} />{filters[key].length > 0 && <span>{filters[key].length}</span>}</button></DropdownMenuTrigger><DropdownMenuContent className="capture-filter-menu" align="start" aria-label={`${label}复选筛选`}>{facets[key].length ? facets[key].map(value => <DropdownMenuCheckboxItem key={value} checked={filters[key].includes(value)} onSelect={event => event.preventDefault()} onCheckedChange={checked => toggleFacet(key, value, checked === true)}>{value === "pending" ? "等待状态码" : value === "unknown" ? "未知应用" : value}</DropdownMenuCheckboxItem>) : <DropdownMenuItem disabled>暂无可选值</DropdownMenuItem>}</DropdownMenuContent></DropdownMenu>;
  }
  const allResources = filters.transport === "all" && filters.protocol === "all" && filters.content === "all" && filters.status === "all" && !filters.search && !filters.resources.length && !filters.methods.length && !filters.statuses.length && !filters.servers.length && !filters.applications.length;
  const contextRow = rows.find(row => row.id === contextId);
  const contextRows = contextRow ? checked.has(contextRow.id) ? rows.filter(row => checked.has(row.id)) : [contextRow] : [];
  const contextIds = contextRows.map(row => row.id);
  const allFavorites = contextRows.length > 0 && contextRows.every(row => row.favorite);
  useEffect(() => {
    if (!list.data || !visible || !connected) return;
    const retained = new Set(captures.map(row => row.id));
    setChecked(previous => {
      const next = new Set([...previous].filter(id => retained.has(id)));
      return next.size === previous.size ? previous : next;
    });
    if (selected !== null && list.data && !retained.has(selected)) setSelected(null);
  }, [captures, list.data, selected, visible, connected]);
  function cancelDrag() {
    if (dragFrame.current !== null) cancelAnimationFrame(dragFrame.current);
    dragFrame.current = null; drag.current = null;
  }
  useEffect(() => cancelDrag, [page, visible]);
  function updateDrag() {
    const active = drag.current;
    if (!active) return;
    const row = document.elementFromPoint(active.x, active.y)?.closest<HTMLElement>("[data-capture-id]");
    const current = Number(row?.dataset.captureId);
    if (row && active.ids.includes(current)) setChecked(captureSelectionRange(active.ids, active.anchor, current, active.base));
  }
  function scrollDrag() {
    dragFrame.current = null;
    const active = drag.current; const scroll = viewport.current;
    if (!active || !active.moved || !scroll) return;
    const box = scroll.getBoundingClientRect();
    const delta = active.y < box.top + 40 ? -16 : active.y > box.bottom - 32 ? 16 : 0;
    if (!delta) return;
    const before = scroll.scrollTop; scroll.scrollTop += delta;
    active.y = Math.max(box.top + 34, Math.min(box.bottom - 4, active.y));
    updateDrag();
    if (scroll.scrollTop !== before) dragFrame.current = requestAnimationFrame(scrollDrag);
  }
  async function copyRows(kind: CaptureCopyKind | "curl") {
    if (!contextIds.length) return;
    try {
      const value = kind === "curl" ? await captureData(commands.exportApiCaptureCurl(contextIds)) : copyCaptureRows(contextRows, kind);
      await navigator.clipboard.writeText(value); toast.success("已复制");
    } catch (error) { toast.error(captureError(error)); }
  }
  function mutate(action: CaptureMutationRequest["action"]) {
    void operate(async () => {
      await captureData(commands.mutateApiCaptures({ ids: contextIds, action }));
      if (action.kind === "delete") { setChecked(new Set()); if (selected !== null && contextIds.includes(selected)) setSelected(null); }
    });
  }
  function selectGroup(kind: "all" | "invert" | "domain" | "path" | "url") {
    if (kind === "all") setChecked(new Set(rows.map(row => row.id)));
    else if (kind === "invert") setChecked(new Set(rows.filter(row => !checked.has(row.id)).map(row => row.id)));
    else if (contextRow) setChecked(matchingCaptureIds(rows, contextRow, kind));
    setSelected(null);
  }
  const offset = useRef(position?.offset ?? 0);
  usePageMetadata<CaptureViewHandoff>("/api", "position", {
    collections, history, previous: previousWorkspace.current, page, historyKind, ip, port, systemProxy, searchOpen, debugFilters: debugFilters[0], favoriteFilters: favoriteFilters[0],
    selected, checked: [...checked], widths: columnWidths, get offset() { return offset.current; },
  });
  const virtualizer = useVirtualizer({ enabled: visible && captureVisible && !!list.data,
    initialOffset: () => offset.current, count: rows.length, getScrollElement: () => viewport.current, estimateSize: () => 32, overscan: 12, getItemKey: index => rows[index]?.id ?? index });
  const items = virtualizer.getVirtualItems();
  async function operate(action: () => Promise<unknown>) {
    if (pending) return; setPending(true);
    try { await action(); await client.invalidateQueries({ queryKey: ["api-capture"] }); }
    catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  async function replay(options: CaptureReplayOptions, ids = contextIds) {
    if (pending || replaying || !ids.length) return;
    setReplaying(true);
    try { const sent = await captureData(commands.replayApiCaptures(ids, options)); toast.success(`已重发 ${sent} 次`); }
    catch (error) { const message = captureError(error); if (message.includes("已取消")) toast.info(message); else toast.error(message); }
    finally { setReplaying(false); await client.invalidateQueries({ queryKey: ["api-capture"] }); }
  }
  function favorite(id: number, value: boolean) { void operate(() => captureData(commands.favoriteApiCapture(id, value))); }
  function start() {
    const value = Number(port);
    if (!/^\d+$/.test(port) || !Number.isInteger(value) || value < 1024 || value > 65535) { toast.warning("端口范围为 1024–65535"); return; }
    void operate(async () => { const next = await captureData(commands.startApiCapture({ ip: ip.trim(), port: value, systemProxy })); client.setQueryData(["api-capture", "status"], next); });
  }
  const statusText = status.error ?? (!isTauri() ? "仅桌面版可捕获" : !connected ? "捕获连接未就绪" : !status.running ? "捕获未启动" : status.paused ? "捕获已暂停 · 代理仍在转发" : "正在捕获");
  const statusTargets = useStatusBarTargets("/api", captureVisible);
  const leftSlot = statusTargets?.left;
  const rightSlot = statusTargets?.right;
  function showPage(next: typeof page) {
    setPage(next);
    if (next === "debug" || next === "favorites" || next === "collections") {
      previousWorkspace.current = next;
    }
    setNavigationBranch(next === "collections" ? next : null);
    if (next !== page) {
      setSelected(null);
      setSearchOpen(false);
      setChecked(new Set());
      anchor.current = null;
      offset.current = 0;
      viewport.current?.scrollTo(0, 0);
    }
    if (next === "collections") setCollectionsOpened(true);
    if (next === "history") setHistoryOpened(true);
    if (next === "settings") setSettingsOpened(true);
  }
  return <div className="api-capture split-pane-page">
    <ResizablePanelGroup orientation="horizontal" className="capture-layout">
    <ResizablePanel id="capture-sidebar" defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size">
    <nav className="capture-navigation" aria-label="接口功能">
      <div className="capture-navigation__header">
        <div className="capture-navigation__title">接口</div>
        <div className="capture-navigation__actions">
          <button type="button" className="icon-button" aria-label={historyNavigation ? "关闭历史记录" : "历史记录"} title={historyNavigation ? "关闭历史记录" : "历史记录"} aria-expanded={historyNavigation} onClick={() => showPage(historyNavigation ? previousWorkspace.current : "history")}>{historyNavigation ? <X size={16} /> : <History size={16} />}</button>
          <button type="button" className="icon-button" aria-label="配置" title="配置" aria-current={page === "settings" ? "page" : undefined} onClick={() => showPage("settings")}><Settings2 size={16} /></button>
        </div>
      </div>
      <div className="capture-navigation__menus" hidden={historyNavigation}>
        <button type="button" className="split-pane-list-item" aria-current={page === "debug" ? "page" : undefined} onClick={() => showPage("debug")}><Activity size={16} />调试</button>
        <button type="button" className="split-pane-list-item" aria-current={favorites ? "page" : undefined} onClick={() => showPage("favorites")}><Star size={16} />收藏</button>
        <SearchField
          className="capture-collection-search" type="search"
          value={collectionSearch} maxLength={256}
          aria-label="搜索集合名称或 URL"
          placeholder="搜索名称或 URL"
          onValueChange={value => { setCollectionSearch(value); showPage("collections"); }}
          onKeyDown={event => {
            if (event.key === "Escape") setCollectionSearch("");
            if (event.key === "Enter") showPage("collections");
          }}
        />
        <Collapsible.Root className="capture-navigation-group" open={collectionsExpanded} onOpenChange={open => { if (open) showPage("collections"); else setNavigationBranch(null); }}>
          <div className="split-pane-list-item capture-navigation-row" aria-current={page === "collections" ? "page" : undefined}>
            <Collapsible.Trigger className="capture-navigation-label" aria-label={collectionsExpanded ? "收起集合" : "展开集合"}>
              <ChevronRight size={14} aria-hidden="true" />
              {collectionsExpanded ? <FolderOpen className="collection-folder" size={16} /> : <Folder className="collection-folder" size={16} />}集合
            </Collapsible.Trigger>
            <button type="button" className="icon-button split-pane-list-action" title="新建集合" aria-label="新建集合" disabled={!isTauri() || collectionBusy}
              onClick={() => { showPage("collections"); setNewCollectionId(crypto.randomUUID()); }}>
              <Plus size={16} />
            </button>
          </div>
          <Collapsible.Content forceMount className="capture-navigation-children"><div className="capture-collection-sidebar" ref={setCollectionSidebar} /></Collapsible.Content>
        </Collapsible.Root>
      </div>
      <div className="capture-navigation__history" hidden={!historyNavigation}>
        <div className="capture-history-sidebar" ref={setHistorySidebar} />
      </div>
    </nav>
    </ResizablePanel>
    <ResizableHandle aria-label="调整接口侧栏宽度" />
    <ResizablePanel id="capture-content" minSize="320px">
    <section className="capture-workspace" aria-label="接口工作区">
      {collectionsOpened && <Suspense fallback={<div className="loading-state capture-empty" role="status">正在加载集合…</div>}><ApiCollectionsWorkspace restored={position?.collections ?? null} onPosition={setCollections} active={page === "collections" && visible} sidebarSlot={collectionSidebar} capture={status}
        search={collectionSearch} newCollectionId={newCollectionId} onNewCollectionClose={() => setNewCollectionId(null)} onBusyChange={setCollectionBusy} /></Suspense>}
      {historyOpened && <Suspense fallback={page === "history" ? <div className="loading-state capture-empty" role="status">正在加载历史…</div> : null}><ApiHistoryWorkspace restored={history} onPosition={setHistory} active={page === "history" && visible} kind={historyKind} onKindChange={setHistoryKind} sidebarSlot={historySidebar} /></Suspense>}
      {settingsOpened && <Suspense fallback={<div className="loading-state capture-empty" role="status">正在加载配置…</div>}><CaptureSettings active={visible && page === "settings"} /></Suspense>}
      {captureVisible && (visible || customReplayIds !== null) && <>
        <div className="capture-proxy-bar"><span className="capture-running-dot" data-running={status.running} title={status.running ? status.paused ? "捕获已暂停，代理仍在运行" : "捕获运行中" : "捕获未启动"} aria-hidden="true" /><span className="capture-proxy-label">代理</span>
          <Select value={ip} onValueChange={setIp} disabled={status.running || pending || !addresses.length}><SelectTrigger className="capture-address-select" aria-label="本机 IPv4 地址"><SelectValue placeholder={interfaces.isPending ? "读取 IPv4…" : "无可用 IPv4"} /></SelectTrigger><SelectContent>{addresses.map(address => <SelectItem key={address.ip} value={address.ip}>{address.ip} · {address.name}</SelectItem>)}</SelectContent></Select><span>:</span><input aria-label="代理端口" className="capture-proxy-port" inputMode="numeric" value={port} disabled={status.running || pending} onChange={e => setPort(e.target.value)} />
          <button type="button" className="icon-button" aria-label="刷新本机 IPv4 地址" title="刷新本机 IPv4 地址" disabled={!isTauri() || status.running || pending || interfaces.isFetching} onClick={() => void interfaces.refetch()}><RefreshCw size={16} /></button>
          <span className="capture-proxy-bar__spacer" />
          {status.error && !status.running && <button type="button" className="icon-button" aria-label="重试还原系统代理" title="重试还原系统代理" disabled={pending} onClick={() => void operate(async () => { client.setQueryData(["api-capture", "status"], await captureData(commands.stopApiCapture())); })}><RefreshCw size={16} /></button>}
          {isTauri() && !connected && <button type="button" className="icon-button" aria-label="重新连接捕获" title="重新连接捕获" onClick={() => setConnectionEpoch(value => value + 1)}><RefreshCw size={16} /></button>}
          <button type="button" className="icon-button capture-system-proxy" aria-label="自动接管系统代理" title="自动接管系统代理；停止后还原" aria-pressed={systemProxy} disabled={status.running || pending} onClick={() => setSystemProxy(value => !value)}><Globe size={16} /></button>
          {status.running && <button type="button" className="icon-button" title={status.paused ? "继续捕获" : "暂停捕获"} aria-label={status.paused ? "继续捕获" : "暂停捕获"} disabled={pending} onClick={() => void operate(async () => { client.setQueryData(["api-capture", "status"], await captureData(commands.pauseApiCapture(!status.paused))); })}>{status.paused ? <Play size={16} /> : <Pause size={16} />}</button>}
          <button type="button" className="icon-button" title={status.running ? "停止捕获" : "启动捕获"} aria-label={status.running ? "停止捕获" : "启动捕获"} disabled={!connected || pending || (!status.running && !ip)} onClick={status.running ? () => void operate(async () => { client.setQueryData(["api-capture", "status"], await captureData(commands.stopApiCapture())); }) : start}>{status.running ? <Square size={16} /> : <Play size={16} />}</button>
          {!favorites && <button type="button" className="icon-button icon-button--destructive" aria-label="清空捕获" title="清空捕获（包含本次收藏）" disabled={!connected || pending || !status.count} onClick={() => void operate(async () => { await captureData(commands.clearApiCapture()); setSelected(null); })}><Trash2 size={16} /></button>}
        </div>
        <div className="capture-filter-bar">
          <div className="capture-filters">
            <button type="button" aria-pressed={allResources} data-state={allResources ? "on" : "off"} title="重置全部筛选" onClick={() => { setFilters(initialFilters); setSearchOpen(false); }}>All</button>
            {filterGroups.map(group => (
              <ToggleGroup.Root className="capture-filter-group" key={group.key} type="single" aria-label={group.label}
                value={filters[group.key] === "all" ? "" : filters[group.key]}
                onValueChange={value => setFilters(f => ({ ...f, [group.key]: value || "all", ...(group.key === "content" ? { resources: [] } : {}) }))}>
                {group.values.map(([value, label]) => <ToggleGroup.Item key={value} value={value}>{label}</ToggleGroup.Item>)}
              </ToggleGroup.Root>
            ))}
            <ToggleGroup.Root className="capture-filter-group" type="multiple" aria-label="资源类型" value={filters.resources}
              onValueChange={resources => setFilters(f => ({ ...f, resources, content: "all" }))}>
              {resourceOptions.map(([value, label]) => <ToggleGroup.Item key={value} value={value}>{label}</ToggleGroup.Item>)}
            </ToggleGroup.Root>
          </div>
          <div className="capture-filter-actions">
            <Popover open={searchOpen} onOpenChange={setSearchOpen}><PopoverTrigger asChild><button type="button" className="icon-button capture-search-trigger" aria-label="搜索捕获" title="搜索捕获" data-filtered={!!filters.search}><Search size={16} /></button></PopoverTrigger><PopoverContent align="end" className="capture-search-popover"><SearchField
              type="search"
              aria-label="搜索捕获"
              placeholder="搜索 URL、方法、状态码、服务器或应用…"
              value={filters.search}
              onValueChange={value => setFilters(f => ({ ...f, search: value }))}
            /></PopoverContent></Popover>
          </div>
        </div>
        <div className="capture-results" ref={setContainer}><ContextMenu><ContextMenuTrigger asChild><div className="capture-table-scroll" ref={viewport} tabIndex={-1}
          onScroll={event => { offset.current = event.currentTarget.scrollTop; }}
          onPointerDownCapture={event => { if (event.button === 0) dismissDetailPointer.current = selected !== null ? event.pointerId : null; }}
          onContextMenu={event => { if (!(event.target instanceof Element) || !event.target.closest("[data-capture-id]")) setContextId(null); }}
          onPointerMove={event => {
            const active = drag.current; if (!active || event.pointerId !== active.pointerId) return;
            active.x = event.clientX; active.y = event.clientY;
            if (hasDragDistance(active.x - active.startX, active.y - active.startY)) active.moved = true;
            if (active.moved) { setSelected(null); updateDrag(); if (dragFrame.current === null) dragFrame.current = requestAnimationFrame(scrollDrag); }
          }}
          onPointerUp={event => {
            const active = drag.current; dismissDetailPointer.current = null; if (!active || event.pointerId !== active.pointerId) return;
            if (!active.moved && !active.modifier && !active.dismissed) setSelected(active.start);
            cancelDrag(); if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
          }} onPointerCancel={cancelDrag} onLostPointerCapture={cancelDrag}
          onKeyDown={event => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "a") { event.preventDefault(); selectGroup("all"); } }}
        ><Table stickyHeader className="capture-table" style={{ width: layout.tableWidth }} aria-label="捕获请求列表" aria-rowcount={rows.length + 1}><colgroup><col style={{ width: 26 }} />{columns.map(column => <col key={column.key} style={{ width: columnWidth(column) }} />)}{layout.trailingWidth > 0 && <col style={{ width: layout.trailingWidth }} />}</colgroup><TableHeader><TableRow><TableHead aria-label="状态" />{columns.map(column => <TableHead key={column.key}><div className="capture-column-size" data-column={column.key} style={{ width: columnWidth(column) - 3 }} ref={element => { if (element) columnHeaders.current.set(column.key, element); else columnHeaders.current.delete(column.key); }} tabIndex={0} aria-label={`${column.label}列宽`} title="拖动右下角或使用左右方向键调整列宽" onKeyDown={event => {
          if (event.target !== event.currentTarget || !["ArrowLeft", "ArrowRight"].includes(event.key)) return;
          event.preventDefault();
          const delta = (event.key === "ArrowRight" ? 1 : -1) * (event.shiftKey ? 40 : 10);
          setColumnWidths(previous => ({ ...expectedWidths.current, ...previous, [column.key]: Math.max(48, Math.min(1200, (previous[column.key] ?? expectedWidths.current[column.key]) + delta)) }));
        }}>{column.key === "methods" || column.key === "statuses" || column.key === "servers" || column.key === "applications" ? facetMenu(column.key, column.label) : <span>{column.label}</span>}</div></TableHead>)}{layout.trailingWidth > 0 && <TableHead className="capture-table-fill" aria-hidden="true" />}</TableRow></TableHeader><TableBody>
          {items.length > 0 && <TableRow aria-hidden="true"><TableCell colSpan={tableColumnCount} style={{ height: items[0]?.start ?? 0, padding: 0, border: 0 }} /></TableRow>}
          {items.map(item => { const row = rows[item.index]; if (!row) return null; return <TableRow key={row.id} data-capture-row="true" data-capture-id={row.id} data-highlight={row.highlight} data-stripe={item.index % 2 === 1} aria-rowindex={item.index + 2} aria-selected={checked.has(row.id)} tabIndex={0}
            onPointerDown={event => {
              if (event.button !== 0 || !viewport.current) return;
              event.preventDefault(); cancelDrag(); event.currentTarget.focus({ preventScroll: true });
              const modifier = event.ctrlKey || event.metaKey || event.shiftKey;
              const ids = rows.map(record => record.id);
              const start = event.shiftKey && anchor.current !== null && ids.includes(anchor.current) ? anchor.current : row.id;
              const base = event.ctrlKey || event.metaKey ? new Set(checked) : new Set<number>();
              if ((event.ctrlKey || event.metaKey) && checked.has(row.id)) base.delete(row.id);
              setChecked(event.ctrlKey || event.metaKey ? checked.has(row.id) ? base : new Set([...base, row.id]) : captureSelectionRange(ids, start, row.id));
              if (!event.shiftKey) anchor.current = row.id;
              drag.current = { pointerId: event.pointerId, anchor: start, start: row.id, ids, base, x: event.clientX, y: event.clientY, startX: event.clientX, startY: event.clientY, moved: false, modifier, dismissed: dismissDetailPointer.current === event.pointerId || selected !== null };
              viewport.current.setPointerCapture(event.pointerId);
            }}
            onContextMenu={() => { cancelDrag(); setContextId(row.id); if (!checked.has(row.id)) setChecked(new Set([row.id])); setSelected(null); }}
            onKeyDown={event => {
              if (event.target !== event.currentTarget) return;
              if (event.key === "Enter") { event.preventDefault(); setChecked(new Set([row.id])); setSelected(row.id); }
              if (event.key === " ") { event.preventDefault(); setChecked(previous => { const next = new Set(previous); if (next.has(row.id)) next.delete(row.id); else next.add(row.id); return next; }); }
            }}>
            <TableCell><span className="capture-row-state" data-state={row.state} title={stateLabels[row.state] ?? row.state}>{row.state === "failed" ? "!" : "●"}</span></TableCell>
            {renderCaptureCells(row, pattern)}{layout.trailingWidth > 0 && <TableCell className="capture-table-fill" aria-hidden="true" />}</TableRow>; })}
          {items.length > 0 && <TableRow aria-hidden="true"><TableCell colSpan={tableColumnCount} style={{ height: virtualizer.getTotalSize() - (items.at(-1)?.end ?? 0), padding: 0, border: 0 }} /></TableRow>}
        </TableBody></Table>
        {rows.length === 0 && <div className="empty-panel capture-empty">
          {favorites ? <Star size={24} /> : <Activity size={24} />}
          <strong>{list.error ? "捕获列表加载失败" : captures.length ? "没有匹配的捕获" : favorites ? "暂无收藏" : "等待捕获请求"}</strong>
          <p>{list.error ? captureError(list.error) : captures.length ? "请调整筛选条件或点击 All 重置筛选" : favorites ? "在调试列表中右键选择收藏，或点击捕获详情中的星标" : status.running ? status.systemProxy ? "系统代理已接管，等待应用发送请求。" : `代理地址 ${status.address}` : interfaces.error ? captureError(interfaces.error) : "启动捕获以查看请求"}</p>
        </div>}
        </div></ContextMenuTrigger><ContextMenuContent className="capture-context-menu" aria-label="捕获记录操作" onCloseAutoFocus={event => { if (openingReplay.current) { event.preventDefault(); openingReplay.current = false; } }}>
          <ContextMenuItem disabled={pending || replaying || !contextIds.length} onSelect={() => void copyRows("curl")}><Copy size={14} />复制 cURL</ContextMenuItem>
          <ContextMenuSub><ContextMenuSubTrigger disabled={!contextIds.length}><Copy size={14} />复制</ContextMenuSubTrigger><ContextMenuSubContent className="capture-context-menu">{([["url", "URL"], ["domain", "域名"], ["path", "路径"], ["row", "行"]] as const).map(([kind, label]) => <ContextMenuItem key={kind} onSelect={() => void copyRows(kind)}>{label}</ContextMenuItem>)}</ContextMenuSubContent></ContextMenuSub>
          <ContextMenuSub><ContextMenuSubTrigger><ListChecks size={14} />选择</ContextMenuSubTrigger><ContextMenuSubContent className="capture-context-menu">{([["all", "全选"], ["invert", "反选"], ["domain", "相同域名"], ["path", "相同路径"], ["url", "相同 URL"]] as const).map(([kind, label]) => <ContextMenuItem key={kind} disabled={!contextRow && kind !== "all" && kind !== "invert"} onSelect={() => selectGroup(kind)}>{label}</ContextMenuItem>)}</ContextMenuSubContent></ContextMenuSub>
          <ContextMenuSeparator />
          <ContextMenuItem disabled={!contextRow || pending} onSelect={() => { if (contextRow) void operate(() => captureData(commands.openApiCaptureBrowser(contextRow.id))); }}><ExternalLink size={14} />浏览器打开</ContextMenuItem>
          <ContextMenuSub><ContextMenuSubTrigger disabled={pending || replaying || !status.running || !contextIds.length}><RotateCw size={14} />重发</ContextMenuSubTrigger><ContextMenuSubContent className="capture-context-menu">{[1, 2, 3, 4, 5].map(times => <ContextMenuItem key={times} onSelect={() => void replay({ times, delayMs: 0, intervalMs: 0 })}>{times} 次</ContextMenuItem>)}<ContextMenuSeparator /><ContextMenuItem onSelect={() => { openingReplay.current = true; setCustomReplayIds([...contextIds]); }}>自定义…</ContextMenuItem></ContextMenuSubContent></ContextMenuSub>
          <ContextMenuSub><ContextMenuSubTrigger disabled={pending || !contextIds.length}><Paintbrush size={14} />高亮</ContextMenuSubTrigger><ContextMenuSubContent className="capture-context-menu">{menuColorOptions.map(color => <ContextMenuCheckboxItem key={color.value} className="menu-color-item" checked={contextRows.length > 0 && contextRows.every(row => row.highlight === highlightMenuColor(color.value))} onSelect={() => mutate({ kind: "highlight", value: highlightMenuColor(color.value) })}><span className="menu-color-swatch" data-menu-color={color.value} aria-hidden="true" />{color.label}</ContextMenuCheckboxItem>)}</ContextMenuSubContent></ContextMenuSub>
          <ContextMenuItem disabled={pending || !contextIds.length} onSelect={() => mutate({ kind: "favorite", value: !allFavorites })}><Star size={14} />{allFavorites ? "取消收藏" : "收藏"}</ContextMenuItem>
          <ContextMenuSeparator />
          <ContextMenuItem variant="destructive" className="capture-context-delete" disabled={pending || !contextIds.length} onSelect={() => mutate({ kind: "delete" })}><Trash2 size={14} />删除</ContextMenuItem>
        </ContextMenuContent></ContextMenu>
        {customReplayIds && <Suspense fallback={null}><CaptureReplayDialog count={customReplayIds.length} enabled={status.running && !pending && !replaying} onClose={() => setCustomReplayIds(null)} onRestoreFocus={() => { const row = viewport.current?.querySelector<HTMLElement>(`[data-capture-id="${customReplayIds[0]}"]`); (row ?? viewport.current)?.focus({ preventScroll: true }); }} onConfirm={options => { const ids = customReplayIds; setCustomReplayIds(null); void replay(options, ids); }} /></Suspense>}
        {visible && selected !== null && list.data && captures.some(row => row.id === selected) && <Suspense fallback={null}><CaptureInspector id={selected} container={container} onClose={() => setSelected(null)} onFavorite={favorite} /></Suspense>}</div>
      </>}
    </section>
    </ResizablePanel>
    </ResizablePanelGroup>
    {leftSlot && createPortal(<span>{statusText}</span>, leftSlot)}
    {rightSlot && createPortal(<span>已选 {rows.filter(row => checked.has(row.id)).length} 条 · 显示 {rows.length} / {favorites ? captures.length : status.count} 条{status.evicted > 0 ? ` · 已淘汰 ${status.evicted} 条` : ""} · 最多保留 300 条</span>, rightSlot)}
  </div>;
}
