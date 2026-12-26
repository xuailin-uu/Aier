import { describe, expect, it } from "vitest";
import type { CaptureSummary, NetworkAdapterSnapshot } from "../../lib/ipc/bindings";
import { captureUrlSegments, parseReplayOptions, captureSelectionRange, matchingCaptureIds, copyCaptureRows, captureColumns, captureColumnLayout, captureAddresses, contentKind, cookiePairs, captureScope, filterCaptures, initialFilters, queryPairs, displayCaptureUrl, serverIp } from "./model";
const sample: CaptureSummary = { collectionSource: null, id: 1, method: "GET", url: "https://localhost/items?q=hello", protocol: "HTTP/2", status: 200, state: "completed", serverAddress: "127.0.0.1:443", durationMs: 42, size: 128, contentType: "application/json", startedAt: "2026-10-29T00:00:00Z", favorite: false, highlight: "none", application: "browser.exe" };
describe("capture filters", () => {
  it("combines text, transport, protocol, body and status filters", () => {
    expect(filterCaptures([sample], { ...initialFilters, search: "LOCALHOST", transport: "https", protocol: "HTTP/2", content: "json", status: "2" })).toEqual([sample]);
    expect(filterCaptures([sample], { ...initialFilters, status: "4" })).toEqual([]);
  });
  it.each([1, 2, 3, 4, 5])("keeps the %ixx group compatible with exact status filters", group => {
    const status = group * 100 + 1;
    const record = { ...sample, status };
    expect(filterCaptures([record], { ...initialFilters, status: String(group), statuses: [String(status)] })).toEqual([record]);
    expect(filterCaptures([record], { ...initialFilters, status: String(group), statuses: [String(status + 1)] })).toEqual([]);
    expect(filterCaptures([{ ...record, status: null }], { ...initialFilters, status: String(group) })).toEqual([]);
  });
  it("supports session favorites independently of filtering", () => {
    const favorite = { ...sample, id: 2, favorite: true };
    const records = [sample, favorite];
    const saved = captureScope(records, true);
    expect(filterCaptures(saved, { ...initialFilters, status: "4" })).toEqual([]);
    expect(filterCaptures(saved, initialFilters)).toEqual([favorite]);
    expect(captureScope(records, false)).toEqual(records);
    expect(captureScope([sample], true)).toEqual([]);
  });
  it("recognizes streaming and upgraded requests", () => {
    expect(filterCaptures([{ ...sample, contentType: "text/event-stream" }], { ...initialFilters, transport: "sse" })).toHaveLength(1);
    expect(filterCaptures([{ ...sample, protocol: "WebSocket" }], { ...initialFilters, transport: "websocket" })).toHaveLength(1);
  });
  it("does not put pending requests into success groups", () => {
    expect(filterCaptures([{ ...sample, status: null }], { ...initialFilters, status: "2" })).toEqual([]);
  });
  it("combines multi-select columns with OR within a column and AND across columns", () => {
    const other = { ...sample, id: 2, method: "POST", status: 404, application: "curl.exe" };
    expect(filterCaptures([sample, other], { ...initialFilters, methods: ["GET", "POST"], statuses: ["200"], servers: ["127.0.0.1"], applications: ["browser.exe"] })).toEqual([sample]);
    expect(filterCaptures([sample], { ...initialFilters, methods: ["POST"] })).toEqual([]);
    expect(filterCaptures([{ ...sample, status: null, application: null }], { ...initialFilters, statuses: ["pending"], applications: ["unknown"] })).toHaveLength(1);
  });
  it("filters CSS and JS as a union and searches application names", () => {
    const css = { ...sample, contentType: "text/css; charset=utf-8" };
    const js = { ...sample, id: 2, contentType: "application/javascript" };
    expect(contentKind(css.contentType)).toBe("css");
    expect(filterCaptures([sample, css, js], { ...initialFilters, resources: ["css", "js"] })).toEqual([css, js]);
    expect(filterCaptures([sample], { ...initialFilters, search: "BROWSER.EXE" })).toEqual([sample]);
  });
  it("hides default URL ports but preserves non-default ports and query values", () => {
    expect(displayCaptureUrl("https://example.test:443/path?q=:443")).toBe("https://example.test/path?q=:443");
    expect(displayCaptureUrl("http://example.test:80/path")).toBe("http://example.test/path");
    expect(displayCaptureUrl("https://[::1]:8443/path")).toBe("https://[::1]:8443/path");
    expect(displayCaptureUrl("https://[::1]:443/path")).toBe("https://[::1]/path");
    expect(displayCaptureUrl("invalid")).toBe("invalid");
    expect(serverIp("127.0.0.1:443")).toBe("127.0.0.1");
    expect(serverIp("[::1]:443")).toBe("::1");
    expect(serverIp("2001:db8::443")).toBe("2001:db8::443");
  });
  it("keeps repeated and empty query parameters", () => {
    expect(queryPairs("https://example.test/?q=one&q=%E4%B8%AD%E6%96%87&empty=")).toEqual([{ name: "q", value: "one" }, { name: "q", value: "中文" }, { name: "empty", value: "" }]);
    expect(queryPairs("not a url")).toEqual([]);
  });
  it("keeps cookie values containing equals signs", () => {
    expect(cookiePairs([{ name: "Cookie", value: "a=x=y; b=2" }])).toEqual([{ name: "a", value: "x=y" }, { name: "b", value: "2" }]);
    expect(cookiePairs([{ name: "Set-Cookie", value: "a=1; Path=/" }, { name: "Set-Cookie", value: "b=2" }], true)).toHaveLength(2);
  });
  it("classifies structured suffixes and media", () => {
    expect(contentKind("application/problem+json; charset=utf-8")).toBe("json");
    expect(contentKind("image/svg+xml")).toBe("xml");
    expect(contentKind("video/mp4")).toBe("media");
    expect(contentKind("application/octet-stream")).toBe("binary");
  });
});

describe("capture interface selection", () => {
  const adapter = (values: Partial<NetworkAdapterSnapshot>): NetworkAdapterSnapshot => ({ id: "nic", name: "Ethernet", description: "", kind: "ethernet", status: "up", isPrimary: false, addresses: [], gateways: ["192.168.1.1"], macAddress: null, mtu: 1500, receiveLinkSpeedBps: null, transmitLinkSpeedBps: null, dhcpEnabled: null, uploadBytesPerSecond: 0, downloadBytesPerSecond: 0, uploadedBytes: 0, downloadedBytes: 0, ...values });
  it("prefers a physical IPv4 even when the VPN has the default route", () => {
    const result = captureAddresses([
      adapter({ name: "Mihomo", kind: "virtual", isPrimary: true, addresses: ["198.18.0.1/30"] }),
      adapter({ name: "VPN", kind: "tunnel", isPrimary: true, addresses: ["10.8.0.2"] }),
      adapter({ addresses: ["fe80::1", "192.168.1.6/24"] }),
    ]);
    expect(result.map(value => value.ip)).toEqual(["192.168.1.6", "10.8.0.2"]);
  });
  it("excludes down, loopback, link local and invalid addresses and deduplicates", () => {
    expect(captureAddresses([adapter({ addresses: ["127.0.0.1", "169.254.1.1", "0.0.0.0", "999.0.0.1", "192.168.1.6", "192.168.1.6/24"] }), adapter({ status: "down", addresses: ["192.168.1.7"] })]).map(value => value.ip)).toEqual(["192.168.1.6"]);
  });
});

describe("capture column layout", () => {
  it("fills an untouched viewport without changing ID at normal window sizes", () => {
    const layout = captureColumnLayout(1600, {});
    expect(layout.tableWidth).toBe(1600);
    expect(layout.trailingWidth).toBe(0);
    expect(layout.widths.id).toBe(56);
    expect(layout.widths.url).toBeGreaterThan(400);
  });
  it.each(captureColumns.map(column => column.key))("shrinking %s never enlarges another field", key => {
    const initial = captureColumnLayout(1600, {});
    const smaller = Math.max(48, initial.widths[key] - 8);
    const next = captureColumnLayout(1600, { ...initial.widths, [key]: smaller });
    expect(next.widths[key]).toBe(smaller);
    for (const column of captureColumns) if (column.key !== key) expect(next.widths[column.key]).toBe(initial.widths[column.key]);
    expect(next.trailingWidth).toBe(initial.widths[key] - smaller);
    expect(next.tableWidth).toBe(1600);
  });
  it("keeps field widths stable across repeated resizes and window changes", () => {
    const initial = captureColumnLayout(1600, {});
    const first = captureColumnLayout(1600, { ...initial.widths, url: 500 });
    const second = captureColumnLayout(1600, { ...first.widths, methods: 80 });
    const wider = captureColumnLayout(1800, second.widths);
    expect(wider.widths).toEqual(second.widths);
    expect(wider.widths.id).toBe(56);
    expect(wider.trailingWidth - second.trailingWidth).toBe(200);
    const narrow = captureColumnLayout(800, second.widths);
    expect(narrow.widths).toEqual(second.widths);
    expect(narrow.trailingWidth).toBe(0);
    expect(narrow.tableWidth).toBeGreaterThan(800);
  });
});


describe("capture row selection and copy", () => {
  it("selects forward and backward ranges without mutating additive selections", () => {
    const base = new Set([9]);
    expect([...captureSelectionRange([1, 2, 3, 4], 2, 4, base)]).toEqual([9, 2, 3, 4]);
    expect([...captureSelectionRange([1, 2, 3, 4], 4, 2)]).toEqual([2, 3, 4]);
    expect([...base]).toEqual([9]);
    expect([...captureSelectionRange([1, 2], 9, 1, base)]).toEqual([9]);
  });
  it("matches domains independently of ports and paths independently of query strings", () => {
    const rows = [sample, { ...sample, id: 2, url: "https://localhost:8443/items?q=other" }, { ...sample, id: 3, url: "https://other.test/items?q=hello" }, { ...sample, id: 4, url: "https://localhost/elsewhere" }];
    expect([...matchingCaptureIds(rows, sample, "domain")]).toEqual([1, 2, 4]);
    expect([...matchingCaptureIds(rows, sample, "path")]).toEqual([1, 2, 3]);
    expect([...matchingCaptureIds(rows, sample, "url")]).toEqual([1]);
  });
  it("copies rows as TSV and URL parts as one line per selection", () => {
    expect(copyCaptureRows([sample], "domain")).toBe("localhost");
    expect(copyCaptureRows([sample], "path")).toBe("/items");
    expect(copyCaptureRows([sample, { ...sample, id: 2 }], "row").split("\n")).toHaveLength(2);
    expect(copyCaptureRows([sample], "row").split("\t")).toHaveLength(8);
  });
});


describe("custom replay options", () => {
  it("accepts defaults and custom counts above quick-menu presets", () => {
    expect(parseReplayOptions({ times: "1", delayMs: "0", intervalMs: "0" }, 1)).toEqual({ ok: true, options: { times: 1, delayMs: 0, intervalMs: 0 } });
    expect(parseReplayOptions({ times: "10", delayMs: "50", intervalMs: "20" }, 2)).toEqual({ ok: true, options: { times: 10, delayMs: 50, intervalMs: 20 } });
  });
  it.each(["", "0", "-1", "1.5", "1e2", "1501"])("rejects invalid repeat input %s", times => {
    expect(parseReplayOptions({ times, delayMs: "0", intervalMs: "0" }, 1).ok).toBe(false);
  });
  it("checks the selected-row total, milliseconds and total schedule", () => {
    expect(parseReplayOptions({ times: "6", delayMs: "0", intervalMs: "0" }, 300).ok).toBe(false);
    expect(parseReplayOptions({ times: "2", delayMs: "60001", intervalMs: "0" }, 1).ok).toBe(false);
    expect(parseReplayOptions({ times: "2", delayMs: "0", intervalMs: "-1" }, 1).ok).toBe(false);
    expect(parseReplayOptions({ times: "2", delayMs: "60000", intervalMs: "60000" }, 1).ok).toBe(false);
    expect(parseReplayOptions({ times: "2", delayMs: "0", intervalMs: "0" }, 0).ok).toBe(false);
  });
});


describe("capture URL display segments", () => {
  it("keeps scheme, delimiter, authority and remaining path separate", () => {
    expect(captureUrlSegments("https://example.test:443/a?q=1#part")).toEqual({ scheme: "https", separator: "://", domain: "example.test", path: "/a?q=1#part" });
    expect(captureUrlSegments("http://[::1]:8080/中文")).toEqual({ scheme: "http", separator: "://", domain: "[::1]:8080", path: "/%E4%B8%AD%E6%96%87" });
    expect(captureUrlSegments("invalid")).toEqual({ scheme: "", separator: "", domain: "", path: "invalid" });
  });
});
