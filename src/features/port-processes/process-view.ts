import type { PortProcessRow, ProcessUsage } from "../../lib/ipc/bindings";
import { filterPortProcessRows, type PortProcessFilters } from "./model";

export const columns = [
  ["name", "名称"], ["pid", "PID"], ["port", "端口号"], ["cpuPercent", "CPU"], ["memoryBytes", "内存"],
  ["readBytesPerSecond", "磁盘读取"], ["writeBytesPerSecond", "磁盘写入"], ["ioBytesPerSecond", "I/O"],
  ["gpuPercent", "GPU"], ["networkBytesPerSecond", "网络"], ["establishedTcp", "连接"], ["source", "来源"],
] as const;
export type SortKey = typeof columns[number][0];
export type ProcessSort = { key: SortKey; descending: boolean };
export type ProcessView = "application" | "list";
export type ProcessItem = {
  id: string;
  row: PortProcessRow;
  members: PortProcessRow[];
  endpoints: PortProcessRow[];
  ports: string;
  usage: ProcessUsage;
  child: boolean;
  group: boolean;
};

// Application keys can be reused by a new process at the same path. Details
// belong to the exact original identities, even if members changed order.
export function processSelection(item: ProcessItem) {
  return { id: item.id, fingerprints: item.members.map(identity).sort() };
}

export function matchProcessSelection(items: readonly ProcessItem[], selected: ReturnType<typeof processSelection> | null) {
  if (!selected) return null;
  const item = items.find(candidate => candidate.id === selected.id);
  if (!item || item.members.length !== selected.fingerprints.length) return null;
  const { fingerprints } = processSelection(item);
  return fingerprints.every((fingerprint, index) => fingerprint === selected.fingerprints[index]) ? item : null;
}

const names = new Intl.Collator("zh-CN", { numeric: true, sensitivity: "base" });

function identity(row: PortProcessRow) {
  return JSON.stringify([row.sourceKind, row.sourceLabel, row.processFingerprint]);
}

// A WebView2 installation can serve several unrelated desktop apps. Resolve
// the owner from this snapshot only, before filtering children or parents.
function withWebViewHosts(rows: readonly PortProcessRow[]) {
  const windows = new Map(rows.flatMap(row =>
    row.sourceKind === "windows" && row.pid !== null ? [[row.pid, row] as const] : []));
  return rows.map(row => {
    if (row.sourceKind !== "windows" || row.processName.toLowerCase() !== "msedgewebview2.exe") return row;
    let parent = row;
    for (let depth = 0; depth < 32 && parent.parentPid !== null; depth++) {
      const next = windows.get(parent.parentPid);
      if (!next || next === parent) break;
      parent = next;
      if (parent.processName.toLowerCase() !== "msedgewebview2.exe") {
        return { ...row, applicationName: "WebView2：" + (parent.applicationName || parent.processName), host: identity(parent) };
      }
    }
    return { ...row, host: identity(parent) };
  });
}

function application(row: PortProcessRow & { host?: string }) {
  // A shared basename (e.g. two node.exe installations) is not a shared stop target.
  const path = row.executablePath;
  if (!path) return identity(row);
  return JSON.stringify([row.sourceKind, row.sourceLabel, row.host,
    row.sourceKind === "windows" ? path.replaceAll("/", "\\").toLowerCase() : path]);
}

function summarize(id: string, endpoints: PortProcessRow[], group: boolean): ProcessItem {
  const row = endpoints[0]!;
  const members = [...new Map(endpoints.map(endpoint => [identity(endpoint), endpoint])).values()];
  const sum = (key: keyof ProcessUsage) => {
    let total = 0;
    for (const member of members) {
      const value = member.usage[key];
      if (value === null) continue;
      total += value;
    }
    return members.some(member => member.usage[key] !== null) ? total : null;
  };
  const usage = members.length === 1 ? row.usage : {
    readBytesPerSecond: sum("readBytesPerSecond"), writeBytesPerSecond: sum("writeBytesPerSecond"),
    gpuPercent: sum("gpuPercent"), networkBytesPerSecond: sum("networkBytesPerSecond"),
    cpuPercent: sum("cpuPercent"), memoryBytes: sum("memoryBytes"),
    ioBytesPerSecond: sum("ioBytesPerSecond"), establishedTcp: sum("establishedTcp"),
  };
  const ports = [...new Set(endpoints.flatMap(item => item.protocol && item.port !== null
    ? [item.protocol.toUpperCase() + " " + item.port] : []))].join(", ");
  return { id, row, members, endpoints, ports, usage, child: false, group };
}

function sortValue(item: ProcessItem, key: SortKey) {
  switch (key) {
    case "name": return item.row.applicationName ?? item.row.processName;
    case "pid": return item.row.pid;
    case "source": return item.row.sourceLabel;
    case "port": return item.endpoints[0]!.port;
    default: return item.usage[key];
  }
}

export function buildProcessView(rows: readonly PortProcessRow[], filters: PortProcessFilters, view: ProcessView,
  sort: ProcessSort, expanded: ReadonlySet<string>): ProcessItem[] {
  const named = withWebViewHosts(rows);
  const matches = new Set(filterPortProcessRows(named, filters).map(identity));
  const grouped = new Map<string, PortProcessRow[]>();
  for (const row of named) {
    const pid = identity(row);
    if (!matches.has(pid)) continue;
    const key = view === "application" ? application(row) : pid;
    const entries = grouped.get(key);
    if (entries) entries.push(row);
    else grouped.set(key, [row]);
  }
  const compare = (a: ProcessItem, b: ProcessItem) => {
    const av = sortValue(a, sort.key);
    const bv = sortValue(b, sort.key);
    if (av === null && bv !== null) return 1;
    if (bv === null && av !== null) return -1;
    const order = typeof av === "number" && typeof bv === "number"
      ? av - bv : names.compare(String(av), String(bv));
    return (sort.descending ? -order : order) || names.compare(a.row.processName, b.row.processName)
      || (a.row.pid ?? 0) - (b.row.pid ?? 0) || a.id.localeCompare(b.id);
  };
  const parents = [...grouped].map(([key, endpoints]) => {
    endpoints.sort((a, b) => (a.port ?? Infinity) - (b.port ?? Infinity) || (a.pid ?? 0) - (b.pid ?? 0));
    return summarize(key, endpoints, view === "application");
  }).sort(compare);
  if (view === "list" || !expanded.size) return parents;
  return parents.flatMap(parent => {
    if (parent.members.length < 2 || !expanded.has(parent.id)) return [parent];
    const children = new Map<string, PortProcessRow[]>();
    for (const endpoint of parent.endpoints) {
      const id = identity(endpoint);
      const entries = children.get(id);
      if (entries) entries.push(endpoint);
      else children.set(id, [endpoint]);
    }
    return [parent, ...[...children].map(([id, entries]) =>
      ({ ...summarize("child:" + id, entries, false), child: true })).sort(compare)];
  });
}

export function bytes(value: number | null, rate = false) {
  if (value === null) return "—";
  const unit = value >= 1024 ** 3 ? 3 : value >= 1024 ** 2 ? 2 : value >= 1024 ? 1 : 0;
  return (value / 1024 ** unit).toFixed(unit ? 1 : 0) + " " + ["B", "KB", "MB", "GB"][unit] + (rate ? "/s" : "");
}

export function heat(value: number | null, full: number) {
  if (value === null || value <= 0) return undefined;
  return Math.min(4, Math.ceil(4 * Math.sqrt(value / full)));
}
