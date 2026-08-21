import type {
  PortProcessRow,
  SystemSourceKind,
} from "../../lib/ipc/bindings";

export type PortProcessCategoryFilter = "all" | "development" | "web" | "database";

export type PortProcessFilters = {
  category: PortProcessCategoryFilter;
  conflictsOnly: boolean;
  listeningOnly: boolean;
  query: string;
  sources: ReadonlySet<SystemSourceKind>;
};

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
    return !query || searchableText(row).includes(query);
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

export function serviceStatusLabel(row: PortProcessRow): string {
  if (row.port === null) return "未监听端口";
  if (!row.localUrl) return row.serviceName ?? "端口正在监听";
  switch (row.probe.state) {
    case "pending":
      return "网站探测中";
    case "reachable": {
      const status = row.probe.statusCode === null ? "HTTP" : `HTTP ${row.probe.statusCode}`;
      const latency = row.probe.latencyMs === null ? "" : ` · ${row.probe.latencyMs} ms`;
      return `${status}${latency}`;
    }
    case "unreachable":
      return "网站不可访问";
    case "notApplicable":
      return row.serviceName ?? "端口正在监听";
  }
}

export function serviceStatusDetail(row: PortProcessRow): string | null {
  if (row.port === null || row.protocol === null) return null;
  if (row.localUrl) return "端口监听 · 网站探测";
  return row.serviceName ? "端口正在监听" : null;
}

function searchableText(row: PortProcessRow): string {
  return [
    row.port,
    row.pid,
    row.parentPid,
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
