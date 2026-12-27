import { SearchField } from "../../components/ui/SearchField";
import { useWorkspaceLease, usePageValue, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { arrayMove, SortableContext, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { DragDropContext, DragHandle, useSortableDrag } from "../../components/ui/DragDrop";
import { Check, Columns3, ChevronDown, LoaderCircle, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import {
  ConfirmDialog, DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, Popover, PopoverContent, PopoverTrigger, DropdownMenuTrigger,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue, ToggleGroup, ToggleGroupItem,
} from "../../components/ui";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { commands, type PortProcessRow, type ProcessStopPreview, type SystemSourceKind } from "../../lib/ipc/bindings";
import { useNetworkTraffic } from "../network/preload";
import { commandData, portProcessErrorMessage } from "./ipc";
import { portProcessQueryKey, portProcessQueryOptions } from "./preload";
import { sourcesWithPortProcessRows, toggleSourceFilter, type PortProcessCategoryFilter } from "./model";
import { buildProcessView, columns, matchProcessSelection, processSelection, type SortKey, type ProcessItem, type ProcessSort, type ProcessView } from "./process-view";
import { ProcessTable } from "./ProcessTable";
import { ProcessDetails } from "./ProcessDetails";
import "./processes.css";

const refreshIntervals = [2000, 5000, 10000, 30000, 60000, 0] as const;
const categories = [
  ["all", "全部"], ["development", "开发进程"], ["web", "Web 服务"], ["database", "数据库"],
] as const;
const sources = [["windows", "Windows"], ["wsl", "WSL"], ["docker", "Docker"]] as const;
type PendingStop = { item: ProcessItem; previews: ProcessStopPreview[] };

export function PortProcessesPage({ selectedSection = true }: { selectedSection?: boolean }) {
  const visible = useWorkspaceVisible();
  const active = selectedSection && visible;
  const generation = useRef<symbol | null>(null);
  const status = useStatusBarTargets("/system/ports");
  const client = useQueryClient();
  const [menu, setMenu] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<PendingStop | null>(null);
  const [selection, setSelection] = usePageValue<ReturnType<typeof processSelection> | null>("/system/ports", "details", null);
  useLayoutEffect(() => {
    if (active) generation.current = Symbol();
    else {
      setPending(null);
      setMenu(null);
    }
    return () => { generation.current = null; };
  }, [active]);
  const lock = useRef(false);
  const [refreshMs, setRefreshMs] = usePageValue<typeof refreshIntervals[number]>("/system/ports", "refreshMs", 2000);
  const polling = active && !menu && !pending && !busy && !selection;
  const interval = polling && refreshMs !== 0 ? refreshMs : false;
  const query = useQuery({
    ...portProcessQueryOptions(),
    enabled: active,
    subscribed: active,
    refetchInterval: interval,
    refetchIntervalInBackground: false,
  });
  // Reuse the Network monitor's adapter totals. Per-process TCP statistics
  // can be unavailable, and their sum cannot account for all adapter traffic.
  const traffic = useNetworkTraffic(active, interval);
  const [view, setView] = usePageValue<ProcessView>("/system/ports", "view", "application");
  const [sort, setSort] = usePageValue<ProcessSort>("/system/ports", "sort", { key: "cpuPercent", descending: true });
  const [search, setSearch] = usePageValue("/system/ports", "search", "");
  useWorkspaceLease("/system/ports", busy, "pending");
  const keyword = useDeferredValue(search);
  const input = useRef<HTMLInputElement>(null);
  const columnPanel = useRef<HTMLDivElement>(null);
  const [category, setCategory] = usePageValue<PortProcessCategoryFilter>("/system/ports", "category", "all");
  const [selected, setSelected] = usePageValue<Set<SystemSourceKind>>("/system/ports", "sources", new Set());
  const [order, setOrder] = usePageValue<SortKey[]>("/system/ports", "columnOrder", columns.map(([key]) => key));
  const [hidden, setHidden] = usePageValue<SortKey[]>("/system/ports", "hiddenColumns", []);
  const [widths, setWidths] = usePageValue<Partial<Record<SortKey, number>>>("/system/ports", "columnWidths", {});
  const visibleColumns = order.filter(key => !hidden.includes(key));
  const [expanded, setExpanded] = usePageValue<Set<string>>("/system/ports", "expanded", new Set());
  const snapshot = active ? query.data : undefined;
  const available = useMemo(() => sourcesWithPortProcessRows(snapshot?.rows ?? []), [snapshot]);
  const options = sources.filter(([key]) => available.has(key) || selected.has(key));
  const selectedNames = sources.filter(([key]) => selected.has(key)).map(([, label]) => label);
  const items = useMemo(() => buildProcessView(snapshot?.rows ?? [], {
    query: keyword, connections: snapshot?.tcpEndpoints ?? {}, category, sources: selected,
  }, view, sort, expanded), [snapshot, keyword, category, selected, view, sort, expanded]);

  const details = matchProcessSelection(items, selection);
  const confirmedMembers = pending && matchProcessSelection(items, processSelection(pending.item));
  useEffect(() => {
    if (pending && !busy && !confirmedMembers) setPending(null);
  }, [busy, confirmedMembers, pending]);
  useEffect(() => {
    if (selection && snapshot && !details && !query.isFetching && !query.isError) {
      setSelection(null);
      toast.info("所选进程已变化，请重新选择。");
    }
  }, [selection, snapshot, details, query.isFetching, query.isError, setSelection]);

  function toggle(id: string) {
    setExpanded(current => {
      // Drop groups that disappeared, including short-lived WebView hosts.
      const next = new Set(items.filter(item => !item.child && current.has(item.id)).map(item => item.id));
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }

  async function refresh() {
    if (!generation.current) {
      await client.invalidateQueries({ queryKey: portProcessQueryKey, refetchType: "none" });
      return;
    }
    try {
      await client.cancelQueries({ queryKey: portProcessQueryKey });
      const [next] = await Promise.all([
        commandData(commands.listPortProcesses({ forceRefresh: true })),
        traffic.refetch(),
      ]);
      client.setQueryData(portProcessQueryKey, next);
    } catch (error) {
      toast.error("刷新失败", { description: portProcessErrorMessage(error) });
    }
  }

  async function run(action: () => Promise<void>) {
    if (lock.current) return;
    lock.current = true;
    setBusy(true);
    try { await action(); }
    catch (error) { toast.error("操作失败", { description: portProcessErrorMessage(error) }); }
    finally { lock.current = false; setBusy(false); }
  }

  async function preview(item: ProcessItem) {
    // Capture the exact members before prompting. Never target a name, a new PID or an unrelated descendant.
    const owner = generation.current;
    const previews: ProcessStopPreview[] = [];
    for (const row of item.members) {
      if (!owner || generation.current !== owner) return;
      const result = await commandData(commands.previewProcessStop({ rowId: row.rowId, mode: "force" }));
      if (result.processFingerprint !== row.processFingerprint) throw new Error("进程已变化，请刷新后重试");
      previews.push(result);
    }
    if (owner && generation.current === owner) setPending({ item, previews });
  }

  async function stop() {
    if (!pending || !confirmedMembers || !generation.current) return;
    const failures: string[] = [];
    for (const target of pending.previews) {
      try {
        await commandData(commands.stopProcess({
          rowId: target.rowId, processFingerprint: target.processFingerprint, mode: target.mode,
        }));
      } catch (error) { failures.push(portProcessErrorMessage(error)); }
    }
    setPending(null);
    if (failures.length) toast.error(`${failures.length} 个进程未能结束`, { description: failures[0] });
    else toast.success(`已结束 ${pending.previews.length} 个进程`);
    await refresh();
  }

  async function mark(row: PortProcessRow) {
    if (row.port === null) return;
    const next = await commandData(commands.setPortDevelopmentMarker({ port: row.port, marked: !row.developmentMarked }));
    client.setQueryData(portProcessQueryKey, next);
    toast.success(row.developmentMarked ? "已取消开发端口标记" : "已标记为开发端口");
  }

  if (!active) return null;
  return <section className="process-page" aria-label="进程与连接">
    <header className="process-heading">
      <h1>进程与连接</h1>
      <Select value={String(refreshMs)} onValueChange={value => {
        const next = refreshIntervals.find(ms => String(ms) === value);
        if (next !== undefined) setRefreshMs(next);
      }}>
        <SelectTrigger size="sm" aria-label="自动刷新间隔"><SelectValue /></SelectTrigger>
        <SelectContent className="system-scroll-surface" align="end">
          {refreshIntervals.map(ms => <SelectItem value={String(ms)} key={ms}>
            {ms === 0 ? "关闭自动刷新" : `每 ${ms / 1000} 秒刷新`}
          </SelectItem>)}
        </SelectContent>
      </Select>
      <button className="icon-button" type="button" title="刷新" aria-label="刷新进程与连接"
        disabled={busy || query.isFetching} onClick={() => void run(refresh)}><RefreshCw size={16} className={busy ? "is-spinning" : undefined}/></button>
    </header>
    <div className="process-filters">
      <SearchField
        className="feature-sidebar-search" inputRef={input} type="search"
        aria-label="搜索进程与连接"
        placeholder="搜索名称、PID、端口、地址或路径"
        value={search}
        onValueChange={setSearch}
      />
      <Select value={category} onValueChange={value => {
        const current = categories.find(([key]) => key === value);
        if (current) setCategory(current[0]);
      }}>
        <SelectTrigger aria-label="进程类别"><SelectValue /></SelectTrigger>
        <SelectContent className="system-scroll-surface">{categories.map(([key,label]) => <SelectItem value={key} key={key}>{label}</SelectItem>)}</SelectContent>
      </Select>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button type="button" className="button button--secondary" aria-label="筛选来源" title={selectedNames.join("、") || "全部来源"}>
            {selectedNames.length === 0 ? "全部来源" : selectedNames.length > 1 ? `${selectedNames.length} 个来源` : selectedNames[0]}<ChevronDown size={14}/>
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="system-scroll-surface">
          <DropdownMenuCheckboxItem checked={!selected.size} onSelect={() => setSelected(new Set())}>全部来源</DropdownMenuCheckboxItem>
          {options.map(([key,label]) => <DropdownMenuCheckboxItem key={key} checked={selected.has(key)}
            onSelect={event => event.preventDefault()} onCheckedChange={() => setSelected(current => toggleSourceFilter(current, key))}>{label}</DropdownMenuCheckboxItem>)}
        </DropdownMenuContent>
      </DropdownMenu>
      <div className="process-view-actions">
        <Popover>
          <PopoverTrigger asChild>
            <button type="button" className="icon-button process-column-trigger" title="调整字段" aria-label="调整字段"><Columns3 size={16}/></button>
          </PopoverTrigger>
          <PopoverContent ref={columnPanel} align="end" className="process-columns system-scroll-surface" aria-label="调整字段"
            onEscapeKeyDown={event => {
              // Let the drag sensor cancel before Escape dismisses the panel.
              if (columnPanel.current?.querySelector("[data-drag-source]")) event.preventDefault();
            }}>
            <div className="process-column-heading">显示字段<button type="button" onClick={() => {
              setOrder(columns.map(([key]) => key)); setHidden([]); setWidths({});
            }}>恢复默认</button></div>
            <DragDropContext onDragEnd={({ active, over }) => {
              if (!over || active.id === over.id) return;
              const from = order.findIndex(key => key === active.id);
              const to = order.findIndex(key => key === over.id);
              if (from >= 0 && to >= 0) setOrder(arrayMove(order, from, to));
            }}>
              <SortableContext items={order} strategy={verticalListSortingStrategy}>
                {order.map(key => {
                  const shown = !hidden.includes(key);
                  return <ProcessColumnOption key={key} field={key} shown={shown}
                    disabled={shown && visibleColumns.length === 1}
                    onToggle={() => setHidden(shown ? [...hidden, key] : hidden.filter(field => field !== key))} />;
                })}
              </SortableContext>
            </DragDropContext>
          </PopoverContent>
        </Popover>
        <ToggleGroup type="single" value={view} aria-label="显示方式" onValueChange={next => {
          if (next === "application" || next === "list") setView(next);
        }}>
          <ToggleGroupItem value="application">按应用</ToggleGroupItem>
          <ToggleGroupItem value="list">按列表</ToggleGroupItem>
        </ToggleGroup>
      </div>
    </div>
    {query.isError && <div className="process-notice" role="alert">{portProcessErrorMessage(query.error)}
      <button className="button button--secondary" type="button" onClick={() => void run(refresh)}>重试</button></div>}
    {query.isPending && <div className="process-state" role="status"><LoaderCircle size={16} className="is-spinning"/>正在读取进程与连接…</div>}
    {snapshot && <>
      {snapshot.truncated && <div className="process-notice" role="status">达到采集上限，仅显示部分进程或连接</div>}
      <ProcessTable snapshot={snapshot} fields={visibleColumns} widths={widths}
        onResize={(key, width) => setWidths(current => ({ ...current, [key]: width }))}
        trafficRate={traffic.data && !traffic.isError ? traffic.data.uploadBytesPerSecond + traffic.data.downloadBytesPerSecond : null}
        items={items} sort={sort} onSort={setSort} expanded={expanded}
        onExpand={toggle} onDetails={item => setSelection(processSelection(item))} onStop={item => void run(() => preview(item))} menu={menu} onMenu={setMenu} busy={busy} />
      {details && <ProcessDetails item={details} snapshot={snapshot} onClose={() => setSelection(null)}
        onMark={row => void run(() => mark(row))} busy={busy}/>}
      {status && createPortal(<span>{snapshot.summary.listeningPorts} 个监听端口</span>, status.left)}
      {status && createPortal(<span className="process-health">{snapshot.sources.map(source =>
        <span key={source.kind} data-health={source.state} title={source.message ?? source.label}>
          {source.label}{source.state === "stale" ? " · 旧数据" : source.state === "unavailable" ? " · 不可用" : ""}
        </span>)}</span>, status.right)}
    </>}
    <ConfirmDialog open={!!confirmedMembers} contentClassName="workspace-dialog" pending={busy}
      title={pending?.item.group ? "结束全部进程" : "结束进程"} confirmLabel="确认结束" pendingLabel="正在结束…"
      description={pending && <>{pending.item.row.applicationName ?? pending.item.row.processName} · {pending.item.row.sourceLabel}
        <span className="process-targets system-scroll-surface">将强制结束当前选中的 {pending.previews.length} 个进程，未保存的数据可能丢失。
          <br/>{pending.item.members.map(row => row.pid ?? row.containerId).join("、")}
          {pending.item.ports && <><br/>{pending.item.ports}</>}</span></>}
      onOpenChange={open => { if (!open) setPending(null); }} onConfirm={() => run(stop)} />
  </section>;
}

function ProcessColumnOption({ field, shown, disabled, onToggle }: {
  field: SortKey; shown: boolean; disabled: boolean; onToggle: () => void;
}) {
  const label = columns.find(([key]) => key === field)![1];
  const { setNodeRef, setActivatorNodeRef, attributes, listeners, style, dragSource } =
    useSortableDrag({ id: field, preview: { label } });
  return <div className="process-column-option drag-owner" ref={setNodeRef} style={style} data-drag-source={dragSource}>
    <DragHandle ref={setActivatorNodeRef} aria-label={`调整${label}的顺序`} title="拖动调整顺序，或按空格后用方向键移动"
      {...attributes} {...listeners} />
    <button type="button" role="checkbox" aria-checked={shown} disabled={disabled} onClick={onToggle}>
      {label}{shown && <Check size={16} aria-hidden="true"/>}
    </button>
  </div>;
}
