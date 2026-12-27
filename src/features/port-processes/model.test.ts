import { applyProcessChanges } from "./preload";
import type { PortProcessSnapshot } from "../../lib/ipc/bindings";
import { describe, expect, it } from "vitest";

import type { PortProcessRow } from "../../lib/ipc/bindings";
import { buildProcessView, bytes, heat, matchProcessSelection, processSelection, type ProcessSort } from "./process-view";
import {
  filterPortProcessRows,
  preferredStopMode,
  serviceStatusDetail,
  serviceStatusLabel,
  sourcesWithPortProcessRows,
  toggleSourceFilter,
} from "./model";

const row: PortProcessRow = {
  applicationName: "Node.js",
  usage: { readBytesPerSecond: 0, writeBytesPerSecond: 0, networkBytesPerSecond: null, gpuPercent: null, cpuPercent: 5, memoryBytes: 1024, ioBytesPerSecond: 0, establishedTcp: 2 },
  rowId: "windows:1:tcp:5173",
  sourceKind: "windows",
  sourceLabel: "Windows",
  processFingerprint: "windows:1:10",
  pid: 18240,
  parentPid: 100,
  containerId: null,
  processName: "node.exe",
  command: "pnpm vite --host 0.0.0.0",
  executablePath: "C:\\Program Files\\nodejs\\node.exe",
  applicationIconKey: "c:\\program files\\nodejs\\node.exe",
  projectPath: "E:\\projects\\front_test",
  projectPathSource: "进程工作目录",
  accessLimited: false,
  isDevelopment: true,
  developmentMarked: false,
  developmentEvidence: ["命令匹配 Vite"],
  port: 5173,
  protocol: "tcp",
  bindAddresses: ["0.0.0.0"],
  relatedPorts: [5173],
  serviceCategory: "web",
  serviceName: "Vite 开发服务器",
  serviceInferred: true,
  localUrl: "http://127.0.0.1:5173/",
  probe: {
    state: "reachable",
    resolvedUrl: "http://127.0.0.1:5173/",
    statusCode: 200,
    latencyMs: 42,
    contentType: "text/html",
    certificateUntrusted: false,
    message: null,
  },
  conflict: null,
  actions: {
    gracefulSupported: true,
    forceSupported: true,
    forceTreeSupported: true,
    gracefulUnavailableReason: null,
    forceUnavailableReason: null,
  },
};

describe("port process filters", () => {
  it.each(["5173", "18240", "node", "pnpm vite", "front_test", "127.0.0.1"])(
    "searches by %s",
    (query) => {
      expect(filterPortProcessRows([row], {
        category: "all",
        query,
        sources: new Set(),
      })).toHaveLength(1);
    },
  );

  it("combines category and environment filters", () => {
    expect(filterPortProcessRows([row], {
      category: "database",
      query: "",
      sources: new Set(),
    })).toHaveLength(0);
    expect(filterPortProcessRows([row], {
      category: "web",
      query: "",
      sources: new Set(["wsl"]),
    })).toHaveLength(0);
  });

  it("uses an empty source set to mean all environments", () => {
    const selected = toggleSourceFilter(new Set(), "wsl");
    expect([...selected]).toEqual(["wsl"]);
    expect(toggleSourceFilter(selected, "wsl").size).toBe(0);
  });

  it("only exposes source filters that returned rows", () => {
    expect([...sourcesWithPortProcessRows([row])]).toEqual(["windows"]);
    expect(sourcesWithPortProcessRows([]).size).toBe(0);
  });

  it("keeps rows whose port or protocol is unavailable", () => {
    const withoutListener = { ...row, port: null, protocol: null };
    expect(filterPortProcessRows([withoutListener], {
      category: "all",
      query: "",
      sources: new Set(),
    })).toHaveLength(1);
  });

  it("keeps listener and website state separate", () => {
    expect(serviceStatusLabel(row)).toBe("HTTP 200 · 42 ms");
    expect(serviceStatusDetail(row)).toBe("端口监听 · 已识别 Web 服务");
    expect(serviceStatusLabel({
      ...row,
      localUrl: null,
      probe: { ...row.probe, state: "pending", resolvedUrl: null },
    })).toBe("HTTP/HTTPS 探测中");
    expect(serviceStatusDetail({
      ...row,
      localUrl: null,
      probe: { ...row.probe, state: "pending", resolvedUrl: null },
    })).toBe("端口监听 · 正在识别 Web 服务");
    expect(serviceStatusLabel({
      ...row,
      localUrl: null,
      serviceName: null,
      serviceCategory: "other",
      probe: { ...row.probe, state: "unreachable", resolvedUrl: null, statusCode: null },
    })).toBe("未检测到 HTTP 服务");
    expect(serviceStatusDetail({
      ...row,
      localUrl: null,
      serviceName: null,
      serviceCategory: "other",
      probe: { ...row.probe, state: "unreachable", resolvedUrl: null, statusCode: null },
    })).toBe("端口正在监听");
    expect(serviceStatusLabel({
      ...row,
      developmentMarked: true,
      probe: { ...row.probe, state: "unreachable", resolvedUrl: null, statusCode: null },
    })).toBe("未探测到网站 · 可手动打开");
    expect(serviceStatusLabel({ ...row, port: null, protocol: null })).toBe("未监听端口");
  });

  it("prefers a graceful stop and falls back to a forced stop", () => {
    expect(preferredStopMode(row.actions)).toBe("graceful");
    expect(preferredStopMode({
      ...row.actions,
      gracefulSupported: false,
    })).toBe("force");
  });
});

describe("进程与连接的聚合与排序", () => {
  const filters = { category: "all" as const, query: "", sources: new Set<never>() };
  const sort: ProcessSort = { key: "cpuPercent", descending: true };
  const secondPort = { ...row, rowId: "extra", port: 8080 };
  const sibling = { ...row, rowId: "sibling", pid: 200, processFingerprint: "w:200", port: null, protocol: null };
  const rows = [row, secondPort, sibling];

  it("同一进程的多个监听端口只统计一次资源、连接和结束目标", () => {
    const app = buildProcessView(rows, filters, "application", sort, new Set());
    expect(app).toHaveLength(1);
    expect(app[0]?.usage).toMatchObject({ cpuPercent: 10, memoryBytes: 2048, establishedTcp: 4 });
    expect(app[0]?.ports).toBe("TCP 5173, TCP 8080");
    expect(app[0]?.members).toHaveLength(2);
    const expanded = buildProcessView(rows, filters, "application", sort, new Set([app[0]!.id]));
    expect(expanded.map(item => item.child)).toEqual([false, true, true]);
    expect(buildProcessView(rows, filters, "list", sort, new Set())).toHaveLength(2);
  });

  it("同名不同路径、来源与受限进程不能混在一起结束", () => {
    const separate = [
      row, { ...sibling, executablePath: "D:\\other\\node.exe" },
      { ...sibling, sourceKind: "wsl" as const, sourceLabel: "Ubuntu" },
      { ...sibling, processFingerprint: "restricted", executablePath: null },
      { ...sibling, processFingerprint: "restricted-two", executablePath: null },
    ];
    expect(buildProcessView(separate, filters, "application", sort, new Set())).toHaveLength(5);
  });

  it("按应用名、PID、端口组合过滤，隐藏成员不加入停止目标", () => {
    const byApp = buildProcessView(rows, { ...filters, query: "node.js" }, "application", sort, new Set());
    expect(byApp[0]?.members).toHaveLength(2);
    const byPort = buildProcessView(rows, { ...filters, query: "8080" }, "application", sort, new Set());
    expect(byPort[0]?.members).toHaveLength(1);
    expect(byPort[0]?.ports).toContain("5173");
    const byPid = buildProcessView(rows, { ...filters, query: "200" }, "list", sort, new Set());
    expect(byPid.map(item => item.row.pid)).toEqual([200]);
  });

  it("可以按 TCP 对端地址或端口搜索", () => {
    const connections = { [sibling.processFingerprint]: ["55123 → [2001:db8::42]:443"] };
    for (const query of ["55123", "2001:DB8", ":443"]) {
      const matches = { ...filters, query, connections };
      expect(buildProcessView(rows, matches, "list", sort, new Set()).map(item => item.row.pid)).toEqual([200]);
    }
  });

  it("按宿主隔离 WebView2，同一宿主下的子进程可一起展开和筛选", () => {
    const webview = { ...row, processName: "msedgewebview2.exe", executablePath: "C:/Edge/msedgewebview2.exe", applicationName: null };
    const snapshot = [row, { ...sibling, applicationName: "另一个应用" },
      { ...webview, pid: 42, parentPid: row.pid, processFingerprint: "wv42" },
      { ...webview, pid: 43, parentPid: 42, processFingerprint: "wv43" },
      { ...webview, pid: 44, parentPid: sibling.pid, processFingerprint: "wv44" }];
    const byHost = buildProcessView(snapshot, { ...filters, query: "webview2：node.js" }, "application", sort, new Set());
    expect(byHost).toHaveLength(1);
    expect(byHost[0]?.members.map(member => member.pid)).toEqual([42, 43]);
    expect(buildProcessView(snapshot, { ...filters, query: "webview2" }, "application", sort, new Set())).toHaveLength(2);
  });

  it("组内只汇总有采样的成员，全无采样则保留缺失状态", () => {
    const app = buildProcessView([row, { ...sibling, usage: { ...row.usage, gpuPercent: 12 } }], filters, "application", sort, new Set());
    expect(app[0]?.usage).toMatchObject({ gpuPercent: 12, networkBytesPerSecond: null });
  });

  it("数值正反排序，空值始终排在最后且保留真实零值", () => {
    const items = [row, { ...sibling, usage: { ...row.usage, cpuPercent: 0 } },
      { ...sibling, pid: 3, processFingerprint: "third", usage: { ...row.usage, cpuPercent: null } }];
    const ordered = (descending: boolean) =>
      buildProcessView(items, filters, "list", { ...sort, descending }, new Set()).map(item => item.usage.cpuPercent);
    expect(ordered(false)).toEqual([0, 5, null]);
    expect(ordered(true)).toEqual([5, 0, null]);
    expect(bytes(null)).toBe("—");
    expect(bytes(0, true)).toBe("0 B/s");
    expect(heat(0, 100)).toBeUndefined();
    expect(heat(1, 100)).toBe(1);
    expect(heat(500, 100)).toBe(4);
  });
});

it("restores changed usage, row ordering, removal and shared icons only against a matching revision", () => {
  const old: PortProcessSnapshot = {
    rows: [row, { ...row, rowId: "removed" }],
    applicationIcons: [{ key: "kept", dataUrl: "original" }, { key: "removed", dataUrl: "gone" }],
    tcpEndpoints: {}, capturedAt: "first", sources: [], truncated: false, revision: 11,
    memoryLoadPercent: 20, summary: { listeningPorts: 1, developmentProcesses: 1, reachableServices: 1, suspectedConflicts: 0 },
  };
  const usage = { ...row.usage, cpuPercent: 20 };
  const added = { ...row, rowId: "added" };
  const snapshot = { ...old, revision: 12, capturedAt: "second", rows: [added], applicationIcons: [] };
  const delta = { snapshot, base: 11, usage: { [row.rowId]: usage }, order: ["added", row.rowId], iconKeys: ["kept"] };
  expect(applyProcessChanges(old, delta)).toEqual({
    ...snapshot, rows: [added, { ...row, usage }], applicationIcons: [old.applicationIcons[0]],
  });
  expect(applyProcessChanges(undefined, delta)).toBeNull();
  expect(applyProcessChanges(old, { ...delta, base: 9 })).toBeNull();
  expect(applyProcessChanges(old, { ...delta, iconKeys: ["missing"] })).toBeNull();
  expect(applyProcessChanges(undefined, { ...delta, base: null })).toBe(snapshot);
});

it("restores process details only for the exact original application members", () => {
  const build = (rows: PortProcessRow[]) => buildProcessView(rows, {
    query: "", sources: new Set(), category: "all",
  }, "application", { key: "name", descending: false }, new Set());
  const second = { ...row, pid: 3, rowId: "other", processFingerprint: "windows:3:1" };
  const original = build([row, second])[0]!;
  const selected = processSelection(original);
  const fresh = build([second, { ...row, port: 4173 }]);
  expect(matchProcessSelection(fresh, selected)).toBe(fresh[0]);
  expect(matchProcessSelection(build([row]), selected)).toBeNull();
  expect(matchProcessSelection(build([row, { ...second, processFingerprint: "windows:3:2" }]), selected)).toBeNull();
  expect(matchProcessSelection([], selected)).toBeNull();
});
