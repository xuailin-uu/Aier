import {
  useCallback,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MutableRefObject,
  type ReactNode,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  AppWindow,
  BookmarkCheck,
  BookmarkMinus,
  BookmarkPlus,
  Box,
  CircleDot,
  Database,
  ExternalLink,
  Globe2,
  Monitor,
  MoreHorizontal,
  Network,
  RefreshCw,
  Search,
  Server,
  ShieldAlert,
  SquareTerminal,
  X,
} from "lucide-react";
import { AlertDialog } from "radix-ui";
import { useLocation } from "react-router-dom";
import { toast } from "sonner";

import {
  CopyButton,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "../../components/ui";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from "../../components/ui/ContextMenu";
import { commands } from "../../lib/ipc/bindings";
import type {
  PortProcessRow,
  PortProcessSnapshot,
  ProcessStopPreview,
  StopMode,
  SystemSourceKind,
} from "../../lib/ipc/bindings";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { commandData, portProcessErrorMessage } from "./ipc";
import {
  filterPortProcessRows,
  isPortProcessPageVisible,
  preferredStopMode,
  serviceStatusDetail,
  serviceStatusLabel,
  sourcesWithPortProcessRows,
  toggleSourceFilter,
  type PortProcessCategoryFilter,
} from "./model";

const queryKey = ["port-processes"] as const;
const rowHeight = 56;

const categoryFilters: Array<{ id: PortProcessCategoryFilter; label: string }> = [
  { id: "all", label: "全部" },
  { id: "development", label: "开发进程" },
  { id: "web", label: "Web 服务" },
  { id: "database", label: "数据库" },
];

const sourceFilters: Array<{ id: SystemSourceKind; label: string }> = [
  { id: "windows", label: "Windows" },
  { id: "wsl", label: "WSL" },
  { id: "docker", label: "Docker" },
];

export function PortProcessesPage() {
  const location = useLocation();
  const split = useWorkspaceTabsStore((state) => state.split);
  const [documentVisible, setDocumentVisible] = useState(() => document.visibilityState !== "hidden");
  const pageVisible = isPortProcessPageVisible(
    location.pathname,
    split?.path ?? null,
    documentVisible,
  );
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey,
    queryFn: () => commandData(commands.listPortProcesses({ forceRefresh: false })),
    enabled: pageVisible,
    staleTime: 0,
    refetchInterval: pageVisible ? 2_000 : false,
    refetchIntervalInBackground: false,
  });
  const [manualRefreshing, setManualRefreshing] = useState(false);
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [category, setCategory] = useState<PortProcessCategoryFilter>("development");
  const [sources, setSources] = useState<Set<SystemSourceKind>>(() => new Set());
  const [conflictsOnly, setConflictsOnly] = useState(false);
  const [listeningOnly, setListeningOnly] = useState(true);
  const [markingPorts, setMarkingPorts] = useState<Set<number>>(() => new Set());
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [selectedSnapshot, setSelectedSnapshot] = useState<PortProcessRow | null>(null);
  const [selectedStale, setSelectedStale] = useState(false);
  const [previewingMode, setPreviewingMode] = useState<StopMode | null>(null);
  const [stopPreview, setStopPreview] = useState<ProcessStopPreview | null>(null);
  const [stopping, setStopping] = useState(false);
  const rowRefs = useRef(new Map<string, HTMLDivElement>());

  const snapshot = query.data;
  const sourcesWithRows = useMemo(
    () => sourcesWithPortProcessRows(snapshot?.rows ?? []),
    [snapshot?.rows],
  );
  const visibleSourceFilters = useMemo(
    () => sourceFilters.filter((filter) => sourcesWithRows.has(filter.id)),
    [sourcesWithRows],
  );
  const applicationIcons = useMemo(
    () => new Map(snapshot?.applicationIcons.map((icon) => [icon.key, icon.dataUrl]) ?? []),
    [snapshot?.applicationIcons],
  );
  const rows = useMemo(
    () => filterPortProcessRows(snapshot?.rows ?? [], {
      category,
      conflictsOnly,
      listeningOnly,
      query: deferredSearch,
      sources,
    }),
    [category, conflictsOnly, deferredSearch, listeningOnly, snapshot?.rows, sources],
  );

  const closeInspector = useCallback(() => {
    const returningId = selectedId;
    setSelectedId(null);
    setSelectedSnapshot(null);
    setSelectedStale(false);
    window.requestAnimationFrame(() => rowRefs.current.get(returningId ?? "")?.focus());
  }, [selectedId]);

  useEffect(() => {
    const updateVisibility = () => setDocumentVisible(document.visibilityState !== "hidden");
    document.addEventListener("visibilitychange", updateVisibility);
    return () => document.removeEventListener("visibilitychange", updateVisibility);
  }, []);

  useEffect(() => {
    if (!selectedId || !snapshot) return;
    const updated = snapshot.rows.find((row) => row.rowId === selectedId);
    if (updated) {
      setSelectedSnapshot(updated);
      setSelectedStale(false);
    } else if (selectedSnapshot) {
      setSelectedStale(true);
    }
  }, [selectedId, selectedSnapshot, snapshot]);

  useEffect(() => {
    const visible = new Set(visibleSourceFilters.map((filter) => filter.id));
    setSources((current) => {
      const next = new Set([...current].filter((source) => visible.has(source)));
      return next.size === current.size ? current : next;
    });
  }, [visibleSourceFilters]);

  useEffect(() => {
    if (!selectedId) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !stopPreview) closeInspector();
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [closeInspector, selectedId, stopPreview]);

  const refreshSnapshot = useCallback(async (forceRefresh: boolean) => {
    const next = await commandData(commands.listPortProcesses({ forceRefresh }));
    queryClient.setQueryData(queryKey, next);
    return next;
  }, [queryClient]);

  const manualRefresh = async () => {
    setManualRefreshing(true);
    try {
      await refreshSnapshot(true);
    } catch (error) {
      toast.error("刷新失败", { description: portProcessErrorMessage(error) });
    } finally {
      setManualRefreshing(false);
    }
  };

  const openInspector = (row: PortProcessRow) => {
    setSelectedId(row.rowId);
    setSelectedSnapshot(row);
    setSelectedStale(false);
  };

  const openService = async (row: PortProcessRow) => {
    try {
      await commandData(commands.openLocalService({ rowId: row.rowId }));
    } catch (error) {
      toast.error("无法打开本地服务", { description: portProcessErrorMessage(error) });
    }
  };

  const toggleDevelopmentMarker = async (row: PortProcessRow) => {
    if (row.port === null || markingPorts.has(row.port)) return;
    const port = row.port;
    const marked = !row.developmentMarked;
    setMarkingPorts((current) => new Set(current).add(port));
    try {
      const next = await commandData(commands.setPortDevelopmentMarker({ port, marked }));
      queryClient.setQueryData(queryKey, next);
      toast.success(marked ? `已标记端口 ${port}` : `已取消端口 ${port} 的标记`, {
        description: marked ? "以后会直接显示在开发进程筛选中" : undefined,
      });
    } catch (error) {
      toast.error("无法保存开发端口标记", { description: portProcessErrorMessage(error) });
    } finally {
      setMarkingPorts((current) => {
        const next = new Set(current);
        next.delete(port);
        return next;
      });
    }
  };

  const previewStop = async (mode: StopMode) => {
    if (!selectedSnapshot || selectedStale) return;
    setPreviewingMode(mode);
    try {
      const preview = await commandData(commands.previewProcessStop({
        rowId: selectedSnapshot.rowId,
        mode,
      }));
      setStopPreview(preview);
    } catch (error) {
      toast.error("无法预检停止操作", { description: portProcessErrorMessage(error) });
    } finally {
      setPreviewingMode(null);
    }
  };

  const confirmStop = async () => {
    if (!stopPreview) return;
    setStopping(true);
    try {
      await commandData(commands.stopProcess({
        rowId: stopPreview.rowId,
        processFingerprint: stopPreview.processFingerprint,
        mode: stopPreview.mode,
      }));
      toast.success("停止请求已完成", { description: stopPreview.processName });
      setStopPreview(null);
      await refreshSnapshot(true);
    } catch (error) {
      toast.error("停止失败", { description: portProcessErrorMessage(error) });
    } finally {
      setStopping(false);
    }
  };

  if (query.isPending && !snapshot) {
    return (
      <div className="port-process-state">
        <RefreshCw className="is-spinning" size={22} aria-hidden="true" />
        正在读取本机端口与进程…
      </div>
    );
  }

  if (query.isError && !snapshot) {
    return (
      <div className="port-process-state port-process-state--error">
        <ShieldAlert size={28} aria-hidden="true" />
        <h1>无法读取端口与进程</h1>
        <p>{portProcessErrorMessage(query.error)}</p>
        <button className="button button--primary" type="button" onClick={() => void query.refetch()}>
          重试
        </button>
      </div>
    );
  }

  return (
    <div className="port-process-page">
      <header className="port-process-header">
        <div className="port-process-heading">
          <div>
            <h1>端口与进程</h1>
            <p>互查本机监听、开发进程和可访问服务</p>
          </div>
          <div className="port-process-refresh">
            <span className="port-process-refresh__status">
              <CircleDot size={12} aria-hidden="true" />
              自动刷新 2s
            </span>
            <button
              className="button button--secondary"
              type="button"
              disabled={manualRefreshing}
              onClick={() => void manualRefresh()}
            >
              <RefreshCw className={manualRefreshing ? "is-spinning" : undefined} size={14} aria-hidden="true" />
              刷新
            </button>
          </div>
        </div>

        <label className="port-process-search">
          <Search size={16} aria-hidden="true" />
          <span className="sr-only">搜索端口与进程</span>
          <input
            value={search}
            placeholder="搜索端口 / PID / 进程 / 命令 / 项目路径 / localhost 地址"
            spellCheck={false}
            onChange={(event) => setSearch(event.target.value)}
          />
          {search && (
            <button type="button" aria-label="清空搜索" title="清空搜索" onClick={() => setSearch("")}>
              <X size={14} aria-hidden="true" />
            </button>
          )}
        </label>

        <SummaryStrip snapshot={snapshot} />

        <div className="port-process-filterbar" aria-label="端口与进程筛选">
          <div className="port-process-filtergroup" aria-label="类型筛选">
            {categoryFilters.map((filter) => (
              <button
                type="button"
                aria-pressed={category === filter.id}
                className={category === filter.id ? "is-active" : undefined}
                key={filter.id}
                onClick={() => setCategory(filter.id)}
              >
                {filter.label}
              </button>
            ))}
          </div>
          {visibleSourceFilters.length > 0 && (
            <>
              <span className="port-process-filter-divider" aria-hidden="true" />
              <div className="port-process-filtergroup" aria-label="环境筛选">
                {visibleSourceFilters.map((filter) => (
                  <button
                    type="button"
                    aria-pressed={sources.has(filter.id)}
                    className={sources.has(filter.id) ? "is-active" : undefined}
                    key={filter.id}
                    onClick={() => setSources((current) => toggleSourceFilter(current, filter.id))}
                  >
                    <SourceIcon kind={filter.id} />
                    {filter.label}
                  </button>
                ))}
              </div>
            </>
          )}
          <button
            className={listeningOnly ? "port-process-listening-filter is-active" : "port-process-listening-filter"}
            type="button"
            aria-pressed={listeningOnly}
            onClick={() => setListeningOnly((current) => !current)}
          >
            <Network size={13} aria-hidden="true" />
            仅显示监听
          </button>
          <button
            className={conflictsOnly ? "port-process-conflict-filter is-active" : "port-process-conflict-filter"}
            type="button"
            aria-pressed={conflictsOnly}
            onClick={() => setConflictsOnly((current) => !current)}
          >
            <AlertTriangle size={13} aria-hidden="true" />
            仅显示冲突
          </button>
        </div>

        <ResultLimitNotice truncated={snapshot?.truncated ?? false} />
      </header>

      <div className={selectedSnapshot ? "port-process-content has-inspector" : "port-process-content"}>
        <PortProcessTable
          rows={rows}
          selectedId={selectedId}
          rowRefs={rowRefs}
          onOpen={openInspector}
          onOpenService={openService}
          applicationIcons={applicationIcons}
          markingPorts={markingPorts}
          onToggleDevelopmentMarker={toggleDevelopmentMarker}
        />
        {selectedSnapshot && (
          <>
            <button
              className="port-process-inspector-backdrop"
              type="button"
              aria-label="关闭端口与进程详情"
              onClick={closeInspector}
            />
            <PortProcessInspector
              row={selectedSnapshot}
              stale={selectedStale}
              previewingMode={previewingMode}
              onClose={closeInspector}
              onOpenService={openService}
              applicationIconDataUrl={selectedSnapshot.applicationIconKey
                ? applicationIcons.get(selectedSnapshot.applicationIconKey)
                : undefined}
              onStop={previewStop}
            />
          </>
        )}
      </div>

      <StopConfirmationDialog
        preview={stopPreview}
        stopping={stopping}
        onOpenChange={(open) => {
          if (!open && !stopping) setStopPreview(null);
        }}
        onConfirm={confirmStop}
      />
    </div>
  );
}

function SummaryStrip({ snapshot }: { snapshot: PortProcessSnapshot | undefined }) {
  const items = [
    ["监听端口", snapshot?.summary.listeningPorts ?? 0],
    ["开发进程", snapshot?.summary.developmentProcesses ?? 0],
    ["可访问服务", snapshot?.summary.reachableServices ?? 0],
    ["疑似冲突", snapshot?.summary.suspectedConflicts ?? 0],
  ] as const;
  return (
    <dl className="port-process-summary">
      {items.map(([label, value]) => (
        <div key={label} className={label === "疑似冲突" && value > 0 ? "has-conflict" : undefined}>
          <dt>{label}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function ResultLimitNotice({ truncated }: { truncated: boolean }) {
  if (!truncated) return null;
  return (
    <div className="port-process-source-health" role="status">
      <span>结果已达到资源上限，仅显示部分数据</span>
    </div>
  );
}

type PortProcessTableProps = {
  rows: PortProcessRow[];
  selectedId: string | null;
  rowRefs: MutableRefObject<Map<string, HTMLDivElement>>;
  onOpen: (row: PortProcessRow) => void;
  onOpenService: (row: PortProcessRow) => void;
  applicationIcons: ReadonlyMap<string, string>;
  markingPorts: ReadonlySet<number>;
  onToggleDevelopmentMarker: (row: PortProcessRow) => void;
};

function PortProcessTable({
  rows,
  selectedId,
  rowRefs,
  onOpen,
  onOpenService,
  applicationIcons,
  markingPorts,
  onToggleDevelopmentMarker,
}: PortProcessTableProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const headerRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 10,
    getItemKey: (index) => rows[index]?.rowId ?? index,
  });

  if (rows.length === 0) {
    return (
      <section className="port-process-table port-process-table--empty" aria-label="端口与进程列表">
        <Network size={28} aria-hidden="true" />
        <h2>没有匹配的端口或进程</h2>
        <p>尝试清空搜索条件，或切换环境与类型筛选。</p>
      </section>
    );
  }

  return (
    <section className="port-process-table" role="table" aria-label="端口与进程列表" aria-rowcount={rows.length}>
      <div className="port-process-table__header-viewport">
        <div className="port-process-table__header" role="row" ref={headerRef}>
          <span role="columnheader">端口</span>
          <span role="columnheader">协议</span>
          <span role="columnheader">应用 / 进程</span>
          <span role="columnheader">绑定地址</span>
          <span role="columnheader">项目 / 命令</span>
          <span role="columnheader">环境</span>
          <span role="columnheader">服务</span>
          <span role="columnheader">状态</span>
          <span role="columnheader">操作</span>
        </div>
      </div>
      <div
        className="port-process-table__scroll"
        ref={scrollRef}
        onScroll={(event) => {
          if (headerRef.current) {
            headerRef.current.style.transform = `translateX(${-event.currentTarget.scrollLeft}px)`;
          }
        }}
      >
        <div className="port-process-table__virtual" style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((virtualRow) => {
            const row = rows[virtualRow.index];
            if (!row) return null;
            const selected = row.rowId === selectedId;
            const statusDetail = serviceStatusDetail(row);
            const applicationIconDataUrl = row.applicationIconKey
              ? applicationIcons.get(row.applicationIconKey)
              : undefined;
            return (
              <ContextMenu key={row.rowId}>
                <ContextMenuTrigger asChild>
                  <div
                    className={`port-process-row${selected ? " is-selected" : ""}${row.conflict ? " has-conflict" : ""}`}
                    role="row"
                    aria-selected={selected}
                    tabIndex={0}
                    ref={(element) => {
                      if (element) rowRefs.current.set(row.rowId, element);
                      else rowRefs.current.delete(row.rowId);
                    }}
                    style={{ transform: `translateY(${virtualRow.start}px)`, height: virtualRow.size }}
                    onClick={() => onOpen(row)}
                    onKeyDown={(event) => handleRowKey(event, () => onOpen(row))}
                  >
                    <span className="port-process-cell port-process-cell--port" role="cell">
                      {row.conflict && <AlertTriangle size={12} aria-label="疑似冲突" />}
                      {row.developmentMarked && (
                        <BookmarkCheck
                          className="port-process-development-marker"
                          size={12}
                          aria-label="手动标记的开发端口"
                        />
                      )}
                      <code>{row.port ?? "—"}</code>
                    </span>
                    <span className="port-process-cell" role="cell">
                      <code>{row.protocol?.toUpperCase() ?? "—"}</code>
                    </span>
                    <span className="port-process-cell port-process-cell--process" role="cell">
                      <ApplicationIcon row={row} dataUrl={applicationIconDataUrl} />
                      <span className="port-process-cell__stack">
                        <strong title={row.processName}>{row.processName}</strong>
                        <small>
                          {row.pid === null ? row.containerId?.slice(0, 12) ?? "无 PID" : `PID ${row.pid}`}
                        </small>
                      </span>
                    </span>
                    <span className="port-process-cell port-process-cell--binding" role="cell">
                      <code title={row.bindAddresses.join("、")}>{row.bindAddresses[0] ?? "—"}</code>
                      {row.bindAddresses.length > 1 && <small>+{row.bindAddresses.length - 1}</small>}
                    </span>
                    <span className="port-process-cell port-process-cell--project" role="cell">
                      <code title={row.projectPath ?? row.executablePath ?? undefined}>
                        {row.projectPath ?? row.executablePath ?? "—"}
                      </code>
                      <small title={row.command ?? undefined}>{row.command ?? "命令不可用"}</small>
                    </span>
                    <span className="port-process-cell" role="cell">
                      <SourceBadge row={row} />
                    </span>
                    <span className="port-process-cell port-process-cell--service-name" role="cell">
                      <strong title={row.serviceName ?? undefined}>{row.serviceName ?? "未识别服务"}</strong>
                      <small>{serviceCategoryText(row.serviceCategory)}{row.serviceInferred ? " · 推断" : ""}</small>
                    </span>
                    <span className="port-process-cell port-process-cell--service" role="cell">
                      <strong className={`probe-state probe-state--${row.probe.state}`}>
                        {serviceStatusLabel(row)}
                      </strong>
                      {statusDetail && <small>{statusDetail}</small>}
                    </span>
                    <span className="port-process-cell port-process-cell--actions" role="cell">
                      {row.localUrl && (
                        <button
                          type="button"
                          onClick={(event) => {
                            event.stopPropagation();
                            void onOpenService(row);
                          }}
                        >
                          打开
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={(event) => {
                          event.stopPropagation();
                          onOpen(row);
                        }}
                      >
                        详情
                      </button>
                    </span>
                  </div>
                </ContextMenuTrigger>
                <ContextMenuContent>
                  <ContextMenuItem
                    disabled={row.port === null || (row.port !== null && markingPorts.has(row.port))}
                    onSelect={() => onToggleDevelopmentMarker(row)}
                  >
                    {row.developmentMarked
                      ? <BookmarkMinus size={14} aria-hidden="true" />
                      : <BookmarkPlus size={14} aria-hidden="true" />}
                    <span>
                      {row.developmentMarked
                        ? `取消端口 ${row.port ?? "—"} 的开发标记`
                        : `标记端口 ${row.port ?? "—"} 为开发端口`}
                    </span>
                  </ContextMenuItem>
                </ContextMenuContent>
              </ContextMenu>
            );
          })}
        </div>
      </div>
    </section>
  );
}

function PortProcessInspector({
  row,
  stale,
  previewingMode,
  onClose,
  onOpenService,
  applicationIconDataUrl,
  onStop,
}: {
  row: PortProcessRow;
  stale: boolean;
  previewingMode: StopMode | null;
  onClose: () => void;
  onOpenService: (row: PortProcessRow) => void;
  applicationIconDataUrl: string | undefined;
  onStop: (mode: StopMode) => void;
}) {
  const identifier = row.pid === null
    ? row.containerId ? `容器 ${row.containerId.slice(0, 12)}` : "无 PID"
    : `PID ${row.pid}`;
  const primaryStopMode = preferredStopMode(row.actions);
  const primaryStopSupported = primaryStopMode === "graceful"
    ? row.actions.gracefulSupported
    : row.actions.forceSupported;
  const primaryStopTitle = primaryStopMode === "graceful"
    ? row.actions.gracefulUnavailableReason ?? "允许进程自行清理后退出"
    : row.actions.forceUnavailableReason ?? "立即结束选中进程";
  const forceStopAvailable = primaryStopMode !== "force" && row.actions.forceSupported;
  const hasMoreStopModes = forceStopAvailable || row.actions.forceTreeSupported;
  const evidenceSummary = row.developmentEvidence.slice(0, 2);
  return (
    <aside className="port-process-inspector" aria-label={`${row.processName} 详情`}>
      <div className="port-process-inspector__heading">
        <div>
          <span className="port-process-inspector__eyebrow">
            {row.port ?? "进程"} {row.protocol ? `· ${row.protocol.toUpperCase()} · 正在监听` : "· 未监听端口"}
          </span>
          <div className="port-process-inspector__title">
            <ApplicationIcon row={row} dataUrl={applicationIconDataUrl} />
            <h2>{row.processName}</h2>
          </div>
          <p>
            {identifier} · {row.sourceLabel}
            {row.developmentMarked ? " · 手动标记" : row.isDevelopment ? " · 开发进程" : ""}
          </p>
        </div>
        <button className="icon-button" type="button" aria-label="关闭详情" title="关闭详情" onClick={onClose}>
          <X size={16} aria-hidden="true" />
        </button>
      </div>

      {stale && (
        <div className="port-process-inspector__stale" role="status">
          <AlertTriangle size={14} aria-hidden="true" />
          进程已结束或端口已释放，以下为最后一次读取的信息。
        </div>
      )}

      <div className="port-process-inspector__quick-actions">
        <button
          className="button button--secondary"
          type="button"
          disabled={stale || !primaryStopSupported || previewingMode !== null}
          title={primaryStopTitle}
          onClick={() => onStop(primaryStopMode)}
        >
          {previewingMode === primaryStopMode && <RefreshCw className="is-spinning" size={13} />}
          停止进程
        </button>
        {hasMoreStopModes && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                className="button button--secondary port-process-inspector__more-stop"
                type="button"
                disabled={stale || previewingMode !== null}
                aria-label="更多停止方式"
                title="更多停止方式"
              >
                <MoreHorizontal size={15} aria-hidden="true" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="port-process-stop-menu" collisionPadding={8}>
              {forceStopAvailable && (
                <DropdownMenuItem variant="destructive" onSelect={() => onStop("force")}>
                  强制结束当前进程
                </DropdownMenuItem>
              )}
              {row.actions.forceTreeSupported && (
                <DropdownMenuItem variant="destructive" onSelect={() => onStop("forceTree")}>
                  结束进程树
                </DropdownMenuItem>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </div>

      <div className="port-process-inspector__scroll">
        <InspectorSection title="进程">
          <InspectorField label="环境"><SourceBadge row={row} /></InspectorField>
          <InspectorField label="标识"><code>{identifier}</code></InspectorField>
          {row.parentPid !== null && <InspectorField label="父 PID"><code>{row.parentPid}</code></InspectorField>}
          {row.serviceName && (
            <InspectorField label="用途">
              <span>{row.serviceName}{row.serviceInferred ? " · 推断" : ""}</span>
            </InspectorField>
          )}
          {evidenceSummary.length > 0 && (
            <InspectorField label="识别">
              <span
                className="port-process-evidence-summary"
                title={row.developmentEvidence.join("；")}
              >
                {evidenceSummary.join(" · ")}
                {row.developmentEvidence.length > evidenceSummary.length
                  ? ` · 另 ${row.developmentEvidence.length - evidenceSummary.length} 项`
                  : ""}
              </span>
            </InspectorField>
          )}
          <InspectorField label="项目">
            {row.projectPath ? (
              <>
                <code title={row.projectPath}>{row.projectPath}</code>
                {row.projectPathSource && <span className="muted-text">{row.projectPathSource}</span>}
              </>
            ) : <span className="muted-text">无法读取</span>}
          </InspectorField>
          {row.executablePath && <InspectorField label="程序"><code title={row.executablePath}>{row.executablePath}</code></InspectorField>}
          <InspectorField label="命令">
            {row.command ? <code className="port-process-command">{row.command}</code> : <span className="muted-text">无法读取</span>}
          </InspectorField>
          {row.accessLimited && (
            <div className="port-process-inline-notice">
              <ShieldAlert size={14} aria-hidden="true" />
              <span>
                Windows 限制了命令或工作目录读取；PID、进程名和端口信息仍可使用，标记端口不需要管理员权限。
              </span>
            </div>
          )}
        </InspectorSection>

        {row.port !== null && (
          <InspectorSection title="端口与服务">
            <InspectorField label="监听">
              <code>{row.bindAddresses.map((address) => `${address}:${row.port}`).join(" · ")}</code>
            </InspectorField>
            <InspectorField label="相关端口">
              <code>{row.relatedPorts.join(" · ") || "—"}</code>
            </InspectorField>
            <InspectorField label="类型">
              <span>{serviceCategoryLabel(row.serviceCategory)}</span>
            </InspectorField>
            {row.localUrl && (
              <div className="port-process-local-service">
                <a href={row.localUrl} onClick={(event) => event.preventDefault()}>{row.localUrl}</a>
                <div>
                  <button
                    className="button button--secondary"
                    type="button"
                    disabled={stale}
                    onClick={() => void onOpenService(row)}
                  >
                    <ExternalLink size={14} aria-hidden="true" />
                    在浏览器打开
                  </button>
                  <CopyButton text={row.localUrl} idleLabel="复制地址" />
                </div>
              </div>
            )}
            <InspectorField label="状态">
              <span className={`probe-state probe-state--${row.probe.state}`}>
                {serviceStatusLabel(row)}
                {row.probe.contentType ? ` · ${row.probe.contentType}` : ""}
              </span>
            </InspectorField>
            {row.probe.certificateUntrusted && (
              <div className="port-process-inline-notice">
                <AlertTriangle size={14} aria-hidden="true" />
                服务使用不受信任的本地 TLS 证书。
              </div>
            )}
          </InspectorSection>
        )}

        {row.conflict && (
          <InspectorSection title="疑似冲突" warning>
            <p>{row.conflict.reason}</p>
            <ul className="port-process-conflict-owners">
              {row.conflict.owners.map((owner) => (
                <li key={owner.rowId}>
                  <strong>{owner.processName}</strong>
                  <span>{owner.pid === null ? owner.sourceLabel : `PID ${owner.pid} · ${owner.sourceLabel}`}</span>
                  {owner.projectPath && <code>{owner.projectPath}</code>}
                </li>
              ))}
            </ul>
            <p className="muted-text">建议先确认项目归属，再优先使用优雅停止。</p>
          </InspectorSection>
        )}

      </div>
    </aside>
  );
}

function InspectorSection({
  title,
  warning = false,
  children,
}: {
  title: string;
  warning?: boolean;
  children: ReactNode;
}) {
  const classes = [
    "port-process-inspector__section",
    warning ? "is-warning" : "",
  ].filter(Boolean).join(" ");
  return (
    <section className={classes}>
      <h3>{title}</h3>
      {children}
    </section>
  );
}

function InspectorField({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="port-process-inspector__field">
      <span>{label}</span>
      <div>{children}</div>
    </div>
  );
}

function StopConfirmationDialog({
  preview,
  stopping,
  onOpenChange,
  onConfirm,
}: {
  preview: ProcessStopPreview | null;
  stopping: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
}) {
  return (
    <AlertDialog.Root open={preview !== null} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="dialog-overlay" />
        {preview && (
          <AlertDialog.Content className="dialog-content port-process-stop-dialog workspace-dialog">
            <AlertDialog.Title>{stopModeLabel(preview.mode)} {preview.processName}</AlertDialog.Title>
            <AlertDialog.Description>{preview.warning}</AlertDialog.Description>
            <dl>
              <div><dt>环境</dt><dd>{preview.sourceLabel}</dd></div>
              <div><dt>方式</dt><dd>{preview.strategy}</dd></div>
              <div><dt>项目</dt><dd><code>{preview.projectPath ?? "无法读取"}</code></dd></div>
              <div><dt>端口</dt><dd><code>{preview.affectedPorts.join("、") || "无"}</code></dd></div>
              <div><dt>子进程</dt><dd>{preview.descendantCount}</dd></div>
            </dl>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary" disabled={stopping}>取消</AlertDialog.Cancel>
              <AlertDialog.Action
                className="button button--destructive"
                disabled={stopping}
                onClick={(event) => {
                  event.preventDefault();
                  void onConfirm();
                }}
              >
                {stopping && <RefreshCw className="is-spinning" size={13} />}
                确认{stopModeLabel(preview.mode)}
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        )}
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

function SourceBadge({ row }: { row: PortProcessRow }) {
  return (
    <span className={`port-process-source port-process-source--${row.sourceKind}`} title={row.sourceLabel}>
      <SourceIcon kind={row.sourceKind} />
      <span>{row.sourceLabel}</span>
    </span>
  );
}

function ApplicationIcon({ row, dataUrl }: { row: PortProcessRow; dataUrl: string | undefined }) {
  if (dataUrl) {
    return (
      <img
        className="port-process-application-icon"
        src={dataUrl}
        alt=""
        draggable={false}
      />
    );
  }
  return (
    <span className={`port-process-application-icon port-process-application-icon--${row.sourceKind}`} aria-hidden="true">
      {row.sourceKind === "windows" ? <AppWindow size={16} /> : <SourceIcon kind={row.sourceKind} />}
    </span>
  );
}

function SourceIcon({ kind }: { kind: SystemSourceKind }) {
  switch (kind) {
    case "windows":
      return <Monitor size={13} aria-hidden="true" />;
    case "wsl":
      return <SquareTerminal size={13} aria-hidden="true" />;
    case "docker":
      return <Box size={13} aria-hidden="true" />;
  }
}

function serviceCategoryLabel(category: PortProcessRow["serviceCategory"]): ReactNode {
  switch (category) {
    case "web":
      return <><Globe2 size={13} aria-hidden="true" /> Web 服务</>;
    case "database":
      return <><Database size={13} aria-hidden="true" /> 数据库</>;
    case "other":
      return <><Server size={13} aria-hidden="true" /> 其他服务</>;
  }
}

function serviceCategoryText(category: PortProcessRow["serviceCategory"]): string {
  switch (category) {
    case "web":
      return "Web";
    case "database":
      return "数据库";
    case "other":
      return "其他";
  }
}

function stopModeLabel(mode: StopMode): string {
  switch (mode) {
    case "graceful":
      return "优雅停止";
    case "force":
      return "强制结束";
    case "forceTree":
      return "结束进程树";
  }
}

function handleRowKey(event: ReactKeyboardEvent<HTMLDivElement>, open: () => void) {
  if (event.key !== "Enter" && event.key !== " ") return;
  event.preventDefault();
  open();
}
