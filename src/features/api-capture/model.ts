import type { CaptureHeader, CaptureSummary, NetworkAdapterSnapshot } from "../../lib/ipc/bindings";
export type CaptureFilters = { search: string; transport: string; protocol: string; content: string; status: string; favorites: boolean };
export const initialFilters: CaptureFilters = { search: "", transport: "all", protocol: "all", content: "all", status: "all", favorites: false };
export function contentKind(value: string): string {
  const type = value.toLowerCase();
  if (type.includes("json")) return "json";
  if (type.includes("xml")) return "xml";
  if (type.includes("html")) return "html";
  if (type.includes("javascript")) return "js";
  if (type.startsWith("image/")) return "image";
  if (/^(audio|video)\//.test(type)) return "media";
  if (type.startsWith("text/")) return "text";
  return "binary";
}
export function filterCaptures(records: readonly CaptureSummary[], filters: CaptureFilters) {
  const search = filters.search.trim().toLowerCase();
  return records.filter(r => {
    const ws = r.protocol === "WebSocket";
    const transport = ws ? "websocket" : r.contentType.includes("text/event-stream") ? "sse" : r.url.startsWith("https:") ? "https" : "http";
    return (!search || `${r.method} ${r.url} ${r.status ?? ""} ${r.serverAddress}`.toLowerCase().includes(search))
      && (!filters.favorites || r.favorite)
      && (filters.transport === "all" || filters.transport === transport)
      && (filters.protocol === "all" || r.protocol.startsWith(filters.protocol))
      && (filters.content === "all" || contentKind(r.contentType) === filters.content)
      && (filters.status === "all" || Math.floor((r.status ?? 0) / 100).toString() === filters.status);
  });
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
