import type {
  PortProcessRow,
  PortProcessSnapshot,
  ProcessActions,
  StopMode,
  SystemSourceKind,
} from "../../lib/ipc/bindings";

export type PortProcessCategoryFilter = "all" | "development" | "web" | "database";

export type PortProcessFilters = {
  category: PortProcessCategoryFilter;
  conflictsOnly: boolean;
  listeningOnly: boolean;
  query: string;
  connections?: PortProcessSnapshot["tcpEndpoints"];
  sources: ReadonlySet<SystemSourceKind>;
};

export type PrimaryStopMode = Exclude<StopMode, "forceTree">;

export function preferredStopMode(actions: ProcessActions): PrimaryStopMode {
  return actions.gracefulSupported ? "graceful" : "force";
}

export function isPortProcessPageVisible(
  currentPath: string,
  splitPath: string | null,
  documentVisible: boolean,
): boolean {
  return documentVisible
    && !currentPath.startsWith("/settings")
    && (currentPath === "/system/ports" || splitPath === "/system/ports");
}

export function filterPortProcessRows(
  rows: readonly PortProcessRow[],
  filters: PortProcessFilters,
): PortProcessRow[] {
  const query = filters.query.trim().toLocaleLowerCase();
  return rows.filter((row) => {
    if (filters.sources.size > 0 && !filters.sources.has(row.sourceKind)) return false;
    if (filters.conflictsOnly && !row.conflict) return false;
    if (filters.listeningOnly && (row.port === null || row.protocol === null)) return false;
    if (filters.category === "development" && !row.isDevelopment) return false;
    if (filters.category === "web" && row.serviceCategory !== "web") return false;
    if (filters.category === "database" && row.serviceCategory !== "database") return false;
    return !query || searchableText(row).includes(query)
      || filters.connections?.[row.processFingerprint]?.some(address => address.toLocaleLowerCase().includes(query));
  });
}

export function toggleSourceFilter(
  current: ReadonlySet<SystemSourceKind>,
  source: SystemSourceKind,
): Set<SystemSourceKind> {
  const next = new Set(current);
  if (next.has(source)) next.delete(source);
  else next.add(source);
  return next;
}

export function sourcesWithPortProcessRows(
  rows: readonly PortProcessRow[],
): ReadonlySet<SystemSourceKind> {
  return new Set(rows.map((row) => row.sourceKind));
}

export function serviceStatusLabel(row: PortProcessRow): string {
  if (row.port === null) return "未监听端口";
  switch (row.probe.state) {
    case "pending":
      return "HTTP/HTTPS 探测中";
    case "reachable": {
      const status = row.probe.statusCode === null ? "HTTP" : `HTTP ${row.probe.statusCode}`;
      const latency = row.probe.latencyMs === null ? "" : ` · ${row.probe.latencyMs} ms`;
      return `${status}${latency}`;
    }
    case "unreachable":
      return row.developmentMarked ? "未探测到网站 · 可手动打开" : "未检测到 HTTP 服务";
    case "notApplicable":
      return row.serviceName ?? "端口正在监听";
  }
}

export function serviceStatusDetail(row: PortProcessRow): string | null {
  if (row.port === null || row.protocol === null) return null;
  switch (row.probe.state) {
    case "pending":
      return "端口监听 · 正在识别 Web 服务";
    case "reachable":
      return "端口监听 · 已识别 Web 服务";
    case "unreachable":
      return row.developmentMarked ? "端口监听 · 手动标记" : "端口正在监听";
    case "notApplicable":
      return row.serviceName ? "端口正在监听" : null;
  }
}

function searchableText(row: PortProcessRow): string {
  return [
    row.port,
    row.pid,
    row.parentPid,
    row.applicationName,
    row.processName,
    row.command,
    row.executablePath,
    row.projectPath,
    row.localUrl,
    row.containerId,
    row.serviceName,
    row.sourceLabel,
    row.protocol,
    ...row.bindAddresses,
    ...row.relatedPorts,
  ]
    .filter((value) => value !== null && value !== undefined)
    .join(" ")
    .toLocaleLowerCase();
}
