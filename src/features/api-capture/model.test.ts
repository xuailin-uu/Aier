import { describe, expect, it } from "vitest";
import type { CaptureSummary, NetworkAdapterSnapshot } from "../../lib/ipc/bindings";
import { captureAddresses, contentKind, cookiePairs, filterCaptures, initialFilters, queryPairs } from "./model";
const sample: CaptureSummary = { id: 1, method: "GET", url: "https://localhost/items?q=hello", protocol: "HTTP/2", status: 200, state: "completed", serverAddress: "127.0.0.1:443", durationMs: 42, size: 128, contentType: "application/json", startedAt: "2026-10-29T00:00:00Z", favorite: false };
describe("capture filters", () => {
  it("combines text, transport, protocol, body and status filters", () => {
    expect(filterCaptures([sample], { ...initialFilters, search: "LOCALHOST", transport: "https", protocol: "HTTP/2", content: "json", status: "2" })).toEqual([sample]);
    expect(filterCaptures([sample], { ...initialFilters, status: "4" })).toEqual([]);
  });
  it("supports session favorites independently of filtering", () => {
    expect(filterCaptures([sample], { ...initialFilters, favorites: true })).toEqual([]);
    expect(filterCaptures([{ ...sample, favorite: true }], { ...initialFilters, favorites: true })).toHaveLength(1);
  });
  it("recognizes streaming and upgraded requests", () => {
    expect(filterCaptures([{ ...sample, contentType: "text/event-stream" }], { ...initialFilters, transport: "sse" })).toHaveLength(1);
    expect(filterCaptures([{ ...sample, protocol: "WebSocket" }], { ...initialFilters, transport: "websocket" })).toHaveLength(1);
  });
  it("does not put pending requests into success groups", () => {
    expect(filterCaptures([{ ...sample, status: null }], { ...initialFilters, status: "2" })).toEqual([]);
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
