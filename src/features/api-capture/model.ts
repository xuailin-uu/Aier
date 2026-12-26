import type { CaptureHeader, CaptureSummary, CaptureReplayOptions, NetworkAdapterSnapshot } from "../../lib/ipc/bindings";
export const captureColumns = [
  { key: "id", label: "ID", width: 56 },
  { key: "methods", label: "方法", width: 96 },
  { key: "url", label: "URL", width: 400 },
  { key: "statuses", label: "状态码", width: 100 },
  { key: "servers", label: "服务器 IP", width: 156 },
  { key: "applications", label: "应用程序", width: 164 },
  { key: "duration", label: "时长", width: 94 },
  { key: "size", label: "大小", width: 84 },
] as const;
export type CaptureColumnKey = typeof captureColumns[number]["key"];
export function captureColumnLayout(viewportWidth: number, overrides: Partial<Record<CaptureColumnKey, number>>) {
  const widths = Object.fromEntries(captureColumns.map(column => [column.key, overrides[column.key] ?? column.width])) as Record<CaptureColumnKey, number>;
  let remaining = Math.max(0, viewportWidth - 26 - Object.values(widths).reduce((sum, width) => sum + width, 0));
  // Automatic fill is only for the untouched layout. Once resizing begins,
  // the caller snapshots all visible widths and blank space stays at the end.
  if (Object.keys(overrides).length === 0) {
    for (const column of [captureColumns[2], ...captureColumns.filter(column => column.key !== "url")]) {
      const added = Math.min(remaining, 1200 - widths[column.key]);
      widths[column.key] += added;
      remaining -= added;
    }
  }
  return { widths, trailingWidth: remaining, tableWidth: 26 + Object.values(widths).reduce((sum, width) => sum + width, 0) + remaining };
}
export type CaptureFilters = { search: string; transport: string; protocol: string; content: string; status: string; methods: string[]; statuses: string[]; servers: string[]; applications: string[]; resources: string[] };
export const initialFilters: CaptureFilters = { search: "", transport: "all", protocol: "all", content: "all", status: "all", methods: [], statuses: [], servers: [], applications: [], resources: [] };
export function contentKind(value: string): string {
  const type = value.toLowerCase();
  if (type.includes("json")) return "json";
  if (type.includes("xml")) return "xml";
  if (type.includes("html")) return "html";
  if (type.includes("css")) return "css";
  if (type.includes("javascript")) return "js";
  if (type.startsWith("image/")) return "image";
  if (/^(audio|video)\//.test(type)) return "media";
  if (type.startsWith("text/")) return "text";
  return "binary";
}
export function captureScope(records: readonly CaptureSummary[], favorites: boolean) {
  return favorites ? records.filter(row => row.favorite) : records;
}

export function filterCaptures(records: readonly CaptureSummary[], filters: CaptureFilters) {
  const search = filters.search.trim().toLowerCase();
  return records.filter(r => {
    const ws = r.protocol === "WebSocket";
    const transport = ws ? "websocket" : r.contentType.includes("text/event-stream") ? "sse" : r.url.startsWith("https:") ? "https" : "http";
    return (!search || `${r.method} ${r.url} ${r.status ?? ""} ${r.serverAddress} ${r.application ?? ""}`.toLowerCase().includes(search))
      && (!filters.methods.length || filters.methods.includes(r.method))
      && (!filters.statuses.length || filters.statuses.includes(r.status === null ? "pending" : String(r.status)))
      && (!filters.servers.length || filters.servers.includes(serverIp(r.serverAddress)))
      && (!filters.applications.length || filters.applications.includes(r.application ?? "unknown"))
      && (!filters.resources.length || filters.resources.includes(contentKind(r.contentType)))
      && (filters.transport === "all" || filters.transport === transport)
      && (filters.protocol === "all" || r.protocol.startsWith(filters.protocol))
      && (filters.content === "all" || contentKind(r.contentType) === filters.content)
      && (filters.status === "all" || Math.floor((r.status ?? 0) / 100).toString() === filters.status);
  });
}
/** Remove only the scheme's default port; preserve non-default ports and IPv6. */
export function displayCaptureUrl(value: string): string {
  try { return new URL(value).href; } catch { return value; }
}
export function serverIp(value: string): string {
  const bracketed = /^\[([^\]]+)\](?::\d+)?$/.exec(value);
  if (bracketed) return bracketed[1]!;
  return /^(?:\d{1,3}\.){3}\d{1,3}:\d+$/.test(value) ? value.slice(0, value.lastIndexOf(":")) : value;
}
export function queryPairs(url: string): CaptureHeader[] {
  try { return [...new URL(url).searchParams].map(([name, value]) => ({ name, value })); } catch { return []; }
}
export function cookiePairs(headers: CaptureHeader[], response = false): CaptureHeader[] {
  return headers.filter(h => h.name.toLowerCase() === (response ? "set-cookie" : "cookie")).flatMap(h => (response ? [h.value] : h.value.split(";")).map(value => {
    const split = value.indexOf("="); return { name: (split < 0 ? value : value.slice(0, split)).trim(), value: split < 0 ? "" : value.slice(split + 1).trim() };
  }));
}
export function headersText(headers: CaptureHeader[]) { return headers.map(h => `${h.name}: ${h.value}`).join("\r\n"); }
export function formatSize(value: number) { return value < 1024 ? `${value} B` : value < 1024 * 1024 ? `${(value / 1024).toFixed(1)} KB` : `${(value / 1024 / 1024).toFixed(1)} MB`; }
export const stateLabels: Record<string, string> = { pending: "传输中", completed: "已完成", failed: "失败", tunnel: "未解密隧道" };

/** Prefer physical, connected IPv4 interfaces over VPN and virtual adapters. */
export function captureAddresses(adapters: readonly NetworkAdapterSnapshot[]) {
  return adapters.filter(adapter => adapter.status === "up")
    .flatMap(adapter => adapter.addresses.map(address => address.split("/")[0] ?? "")
      .filter(ip => /^(?:\d{1,3}\.){3}\d{1,3}$/.test(ip) && ip.split(".").every(part => Number(part) <= 255)
        && !/^(?:127\.|169\.254\.|0\.|198\.(?:18|19)\.)/.test(ip))
      .map(ip => ({ ip, name: adapter.name, rank: (adapter.kind === "ethernet" || adapter.kind === "wifi" ? 0 : 4) + (adapter.isPrimary ? 0 : 1) + (adapter.gateways.length ? 0 : 2) })))
    .sort((a, b) => a.rank - b.rank || a.name.localeCompare(b.name) || a.ip.localeCompare(b.ip))
    .filter((value, index, values) => values.findIndex(other => other.ip === value.ip) === index);
}

export type CaptureCopyKind = "url" | "domain" | "path" | "row";
export function captureUrlPart(value: string, kind: "url" | "domain" | "path") {
  try {
    const url = new URL(value);
    return kind === "domain" ? url.hostname : kind === "path" ? url.pathname : url.href;
  } catch { return kind === "url" ? value : ""; }
}
export function copyCaptureRows(records: readonly CaptureSummary[], kind: CaptureCopyKind) {
  return records.map(row => kind !== "row" ? captureUrlPart(row.url, kind) : [row.id, row.method, displayCaptureUrl(row.url), row.status ?? "", serverIp(row.serverAddress), row.application ?? "未知应用", `${row.durationMs} ms`, formatSize(row.size)].map(value => String(value).replace(/[\t\r\n]+/g, " ")).join("\t")).join("\n");
}
export function captureSelectionRange(ids: readonly number[], anchor: number, current: number, base: ReadonlySet<number> = new Set()) {
  const start = ids.indexOf(anchor); const end = ids.indexOf(current);
  if (start < 0 || end < 0) return new Set(base);
  return new Set([...base, ...ids.slice(Math.min(start, end), Math.max(start, end) + 1)]);
}
export function matchingCaptureIds(records: readonly CaptureSummary[], reference: CaptureSummary, kind: "url" | "domain" | "path") {
  const value = captureUrlPart(reference.url, kind);
  return new Set(records.filter(row => value !== "" && captureUrlPart(row.url, kind) === value).map(row => row.id));
}


export type ReplayDraft = { times: string; delayMs: string; intervalMs: string };
export function parseReplayOptions(draft: ReplayDraft, selected: number): { ok: true; options: CaptureReplayOptions } | { ok: false; field: keyof ReplayDraft; message: string } {
  if (selected < 1 || selected > 300) return { ok: false, field: "times", message: "请选择 1–300 条有效捕获记录" };
  for (const key of ["times", "delayMs", "intervalMs"] as const) {
    const value = draft[key].trim(); const number = Number(value);
    const min = key === "times" ? 1 : 0; const max = key === "times" ? Math.floor(1500 / selected) : 60000;
    if (!/^\d+$/.test(value) || !Number.isSafeInteger(number) || number < min || number > max) return { ok: false, field: key, message: key === "times" ? `次数须为 1–${max} 的整数` : `${key === "delayMs" ? "延时" : "间隔"}须为 0–60000ms 的整数` };
  }
  const options = { times: Number(draft.times), delayMs: Number(draft.delayMs), intervalMs: Number(draft.intervalMs) };
  if (options.delayMs + options.intervalMs * (selected * options.times - 1) >= 120000) return { ok: false, field: "intervalMs", message: "延时与间隔的总等待时间须小于 120000ms" };
  return { ok: true, options };
}


export function captureUrlSegments(value: string) {
  const formatted = displayCaptureUrl(value);
  const match = /^(https?)(:\/\/)([^/?#]*)(.*)$/i.exec(formatted);
  return match ? { scheme: match[1]!, separator: match[2]!, domain: match[3]!, path: match[4]! } : { scheme: "", separator: "", domain: "", path: formatted };
}
