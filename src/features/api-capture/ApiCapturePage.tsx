import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { isTauri } from "@tauri-apps/api/core";
import { Collapsible, ToggleGroup } from "radix-ui";
import { Activity, ChevronRight, Folder, Globe, Pause, Play, RefreshCw, Search, Settings2, Square, Star, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CaptureStatus } from "../../lib/ipc/bindings";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { CaptureInspector } from "./CaptureInspector";
import { CaptureSettings } from "./CaptureSettings";
import { captureData, captureError, connectCapture } from "./api";
import { captureAddresses, filterCaptures, formatSize, initialFilters, stateLabels, type CaptureFilters } from "./model";
import "./capture.css";

const filterGroups = [
  { key: "transport", label: "传输类型", values: [["all", "All"], ["http", "HTTP"], ["https", "HTTPS"], ["websocket", "WebSocket"], ["sse", "SSE"]] },
  { key: "protocol", label: "HTTP 版本", values: [["all", "全部版本"], ["HTTP/1", "HTTP1"], ["HTTP/2", "HTTP2"]] },
  { key: "content", label: "内容类型", values: [["all", "全部类型"], ["json", "JSON"], ["xml", "XML"], ["text", "文本"], ["html", "HTML"], ["js", "JS"], ["image", "图片"], ["media", "媒体"], ["binary", "二进制"]] },
  { key: "status", label: "状态码", values: [["all", "全部状态"], ["1", "1xx"], ["2", "2xx"], ["3", "3xx"], ["4", "4xx"], ["5", "5xx"]] },
] as const;
const emptyStatus: CaptureStatus = { running: false, paused: false, systemProxy: false, error: null, address: "", count: 0, evicted: 0, revision: 0 };
export function ApiCapturePage() {
  const client = useQueryClient();
  const [page, setPage] = useState<"debug" | "settings">("debug");
  const [ip, setIp] = useState("");
  const [systemProxy, setSystemProxy] = useState(true);
  const [port, setPort] = useState("9000");
  const [filters, setFilters] = useState<CaptureFilters>(initialFilters);
  const [selected, setSelected] = useState<number | null>(null);
  const [pending, setPending] = useState(false);
  const [connected, setConnected] = useState(false);
  const [connectionEpoch, setConnectionEpoch] = useState(0);
  const [container, setContainer] = useState<HTMLElement | null>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const revision = useRef(-1);
  const lastError = useRef<string | null>(null);
  const location = useLocation();
  const inSplit = useWorkspaceTabsStore(s => s.split?.path === "/api");
  const visible = location.pathname === "/api" || (inSplit && !location.pathname.startsWith("/settings"));
  const list = useQuery({ queryKey: ["api-capture", "list"], queryFn: () => captureData(commands.listApiCaptures()), enabled: isTauri() && connected, retry: false, gcTime: 0 });
  const statusQuery = useQuery<CaptureStatus>({ queryKey: ["api-capture", "status"], queryFn: () => emptyStatus, enabled: false, initialData: emptyStatus, gcTime: 0 });
  const status = statusQuery.data;
  const interfaces = useQuery({ queryKey: ["capture-interfaces"], queryFn: () => captureData(commands.getNetworkSnapshot()), enabled: isTauri() && !status.running, staleTime: 60_000, retry: false });
  const addresses = useMemo(() => captureAddresses(interfaces.data?.adapters ?? []), [interfaces.data]);
  useEffect(() => { if (!status.running && addresses.length && !addresses.some(address => address.ip === ip)) setIp(addresses[0]!.ip); }, [addresses, ip, status.running]);
  useEffect(() => {
    if (!isTauri()) return;
    revision.current = -1;
    return connectCapture(async notice => {
      if (notice.status.error && notice.status.error !== lastError.current) toast.error(notice.status.error);
      lastError.current = notice.status.error;
      setConnected(true); client.setQueryData(["api-capture", "status"], notice.status);
      if (revision.current !== notice.status.revision) {
        revision.current = notice.status.revision;
        await Promise.all([client.invalidateQueries({ queryKey: ["api-capture", "list"] }), client.invalidateQueries({ queryKey: ["api-capture", "detail"] })]);
      }
    }, error => { setConnected(false); toast.error(captureError(error)); });
  }, [client, connectionEpoch]);
  const rows = useMemo(() => filterCaptures(list.data ?? [], filters), [list.data, filters]);
  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => viewport.current, estimateSize: () => 32, overscan: 12, getItemKey: index => rows[index]?.id ?? index });
  const items = virtualizer.getVirtualItems();
  async function operate(action: () => Promise<unknown>) {
    if (pending) return; setPending(true);
    try { await action(); await client.invalidateQueries({ queryKey: ["api-capture"] }); }
    catch (error) { toast.error(captureError(error)); } finally { setPending(false); }
  }
  function favorite(id: number, value: boolean) { void operate(() => captureData(commands.favoriteApiCapture(id, value))); }
  function start() {
    const value = Number(port);
    if (!/^\d+$/.test(port) || !Number.isInteger(value) || value < 1024 || value > 65535) { toast.warning("端口范围为 1024–65535"); return; }
    void operate(async () => { const next = await captureData(commands.startApiCapture({ ip: ip.trim(), port: value, systemProxy })); client.setQueryData(["api-capture", "status"], next); });
  }
  const statusText = status.error ?? (!isTauri() ? "仅桌面版可捕获" : !connected ? "捕获连接未就绪" : !status.running ? "捕获未启动" : status.paused ? "捕获已暂停 · 代理仍在转发" : "正在捕获");
  const leftSlot = visible ? document.getElementById("bottom-status-bar-left-slot") : null;
  const rightSlot = visible ? document.getElementById("bottom-status-bar-right-slot") : null;
  return <div className="api-capture split-pane-page">
    <ResizablePanelGroup orientation="horizontal" className="capture-layout">
    <ResizablePanel id="capture-sidebar" defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size">
    <nav className="capture-navigation" aria-label="接口功能"><div className="capture-navigation__title">接口</div>
      <button type="button" className="split-pane-list-item" aria-current={page === "debug" ? "page" : undefined} onClick={() => setPage("debug")}><Activity size={16} />调试</button>
      <Collapsible.Root><Collapsible.Trigger className="split-pane-list-item capture-collection" disabled title="集合设计待提供，暂不实现"><Folder size={16} />集合<ChevronRight size={14} /></Collapsible.Trigger></Collapsible.Root>
      <button type="button" className="split-pane-list-item" aria-current={page === "settings" ? "page" : undefined} onClick={() => { setPage("settings"); setSelected(null); }}><Settings2 size={16} />配置</button>
    </nav>
    </ResizablePanel>
    <ResizableHandle className="capture-resizer" aria-label="调整接口侧栏宽度" />
    <ResizablePanel id="capture-content" minSize="320px">
    <section className="capture-workspace" aria-label="接口工作区" ref={setContainer}>
      {page === "settings" ? <CaptureSettings /> : <>
        <div className="capture-proxy-bar"><span className="capture-running-dot" data-running={status.running && !status.paused} aria-hidden="true" /><span className="capture-proxy-label">代理</span>
          <Select value={ip} onValueChange={setIp} disabled={status.running || pending || !addresses.length}><SelectTrigger className="capture-address-select" aria-label="本机 IPv4 地址"><SelectValue placeholder={interfaces.isPending ? "读取 IPv4…" : "无可用 IPv4"} /></SelectTrigger><SelectContent>{addresses.map(address => <SelectItem key={address.ip} value={address.ip}>{address.ip} · {address.name}</SelectItem>)}</SelectContent></Select><span>:</span><input aria-label="代理端口" className="capture-proxy-port" inputMode="numeric" value={port} disabled={status.running || pending} onChange={e => setPort(e.target.value)} />
          <button type="button" className="icon-button" aria-label="刷新本机 IPv4 地址" title="刷新本机 IPv4 地址" disabled={!isTauri() || status.running || pending || interfaces.isFetching} onClick={() => void interfaces.refetch()}><RefreshCw size={16} /></button>
          <span className="capture-proxy-bar__spacer" />
          {status.error && !status.running && <button type="button" className="icon-button" aria-label="重试还原系统代理" title="重试还原系统代理" disabled={pending} onClick={() => void operate(async () => { client.setQueryData(["api-capture", "status"], await captureData(commands.stopApiCapture())); })}><RefreshCw size={16} /></button>}
          {isTauri() && !connected && <button type="button" className="icon-button" aria-label="重新连接捕获" title="重新连接捕获" onClick={() => setConnectionEpoch(value => value + 1)}><RefreshCw size={16} /></button>}
          <button type="button" className="icon-button capture-system-proxy" aria-label="自动接管系统代理" title="自动接管系统代理；停止后还原" aria-pressed={systemProxy} disabled={status.running || pending} onClick={() => setSystemProxy(value => !value)}><Globe size={16} /></button>
          {status.running && <button type="button" className="icon-button" title={status.paused ? "继续捕获" : "暂停捕获"} aria-label={status.paused ? "继续捕获" : "暂停捕获"} disabled={pending} onClick={() => void operate(async () => { client.setQueryData(["api-capture", "status"], await captureData(commands.pauseApiCapture(!status.paused))); })}>{status.paused ? <Play size={15} /> : <Pause size={15} />}</button>}
          <button type="button" className="icon-button" title={status.running ? "停止捕获" : "启动捕获"} aria-label={status.running ? "停止捕获" : "启动捕获"} disabled={!connected || pending || !ip} onClick={status.running ? () => void operate(async () => { client.setQueryData(["api-capture", "status"], await captureData(commands.stopApiCapture())); }) : start}>{status.running ? <Square size={15} /> : <Play size={15} />}</button>
          <button type="button" className="icon-button icon-button--destructive" aria-label="清空捕获" title="清空捕获（包含本次收藏）" disabled={!connected || pending || !status.count} onClick={() => void operate(async () => { await captureData(commands.clearApiCapture()); setSelected(null); })}><Trash2 size={16} /></button>
        </div>
        <div className="capture-toolbar"><label className="capture-search"><Search size={16} /><input type="search" aria-label="搜索捕获" placeholder="搜索 URL、方法、状态码或服务器…" value={filters.search} onChange={e => setFilters(f => ({ ...f, search: e.target.value }))} /></label><div className="capture-toolbar__actions"><button type="button" className="icon-button capture-favorite" aria-label="我的收藏" title="我的收藏" aria-pressed={filters.favorites} onClick={() => setFilters(f => ({ ...f, favorites: !f.favorites }))}><Star size={16} /></button></div></div>
        <div className="capture-filters">{filterGroups.map(group => <ToggleGroup.Root className="capture-filter-group" key={group.key} type="single" value={filters[group.key]} aria-label={group.label} onValueChange={value => { if (value) setFilters(f => ({ ...f, [group.key]: value })); }}>{group.values.map(([value, label]) => <ToggleGroup.Item key={value} value={value}>{label}</ToggleGroup.Item>)}</ToggleGroup.Root>)}</div>
        <div className="capture-table-scroll" ref={viewport}><Table className="capture-table" aria-label="捕获请求列表" aria-rowcount={rows.length + 1}><TableHeader><TableRow><TableHead aria-label="状态" /><TableHead>ID</TableHead><TableHead>方法</TableHead><TableHead>URL</TableHead><TableHead>状态码</TableHead><TableHead>服务器 IP</TableHead><TableHead>时长</TableHead><TableHead>大小</TableHead><TableHead>收藏</TableHead></TableRow></TableHeader><TableBody>
          {items.length > 0 && <TableRow aria-hidden="true"><TableCell colSpan={9} style={{ height: items[0]?.start ?? 0, padding: 0, border: 0 }} /></TableRow>}
          {items.map(item => { const row = rows[item.index]; if (!row) return null; return <TableRow key={row.id} aria-rowindex={item.index + 2} aria-selected={selected === row.id} tabIndex={0} onClick={event => { event.currentTarget.focus(); setSelected(row.id); }} onKeyDown={e => { if (e.target !== e.currentTarget) return; if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSelected(row.id); } }}><TableCell><span className="capture-row-state" data-state={row.state} title={stateLabels[row.state] ?? row.state}>{row.state === "failed" ? "!" : "●"}</span></TableCell><TableCell>{row.id}</TableCell><TableCell>{row.method}</TableCell><TableCell title={row.url}>{row.url}</TableCell><TableCell>{row.status ?? "—"}</TableCell><TableCell title={row.serverAddress}>{row.serverAddress || "—"}</TableCell><TableCell>{row.durationMs} ms</TableCell><TableCell>{formatSize(row.size)}</TableCell><TableCell><button type="button" className="icon-button capture-favorite" aria-label={row.favorite ? "取消收藏" : "收藏捕获"} aria-pressed={row.favorite} disabled={pending} onClick={e => { e.stopPropagation(); favorite(row.id, !row.favorite); }}><Star size={14} /></button></TableCell></TableRow>; })}
          {items.length > 0 && <TableRow aria-hidden="true"><TableCell colSpan={9} style={{ height: virtualizer.getTotalSize() - (items.at(-1)?.end ?? 0), padding: 0, border: 0 }} /></TableRow>}
        </TableBody></Table>
        {rows.length === 0 && <div className="capture-empty"><Activity size={28} /><strong>{list.error ? "捕获列表加载失败" : filters.favorites ? "没有收藏的捕获" : (list.data?.length ?? 0) > 0 ? "没有匹配的捕获" : "等待捕获请求"}</strong><p>{list.error ? captureError(list.error) : status.running ? status.systemProxy ? "系统代理已接管，等待应用发送请求。" : `代理地址 ${status.address}` : interfaces.error ? captureError(interfaces.error) : "启动捕获以查看请求"}</p></div>}
        </div>
        <CaptureInspector id={selected} container={container} onClose={() => setSelected(null)} onFavorite={favorite} />
      </>}
    </section>
    </ResizablePanel>
    </ResizablePanelGroup>
    {leftSlot && createPortal(<span>{statusText}</span>, leftSlot)}
    {rightSlot && createPortal(<span>显示 {rows.length} / {status.count} 条{status.evicted > 0 ? ` · 已淘汰 ${status.evicted} 条` : ""} · 最多保留 300 条</span>, rightSlot)}
  </div>;
}
