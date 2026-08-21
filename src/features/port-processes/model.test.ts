import { describe, expect, it } from "vitest";

import type { PortProcessRow } from "../../lib/ipc/bindings";
import {
  filterPortProcessRows,
  isPortProcessPageVisible,
  serviceStatusDetail,
  serviceStatusLabel,
  toggleSourceFilter,
} from "./model";

const row: PortProcessRow = {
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
        conflictsOnly: false,
        listeningOnly: false,
        query,
        sources: new Set(),
      })).toHaveLength(1);
    },
  );

  it("combines category, environment, and conflict filters", () => {
    expect(filterPortProcessRows([row], {
      category: "database",
      conflictsOnly: false,
      listeningOnly: false,
      query: "",
      sources: new Set(),
    })).toHaveLength(0);
    expect(filterPortProcessRows([row], {
      category: "web",
      conflictsOnly: false,
      listeningOnly: false,
      query: "",
      sources: new Set(["wsl"]),
    })).toHaveLength(0);
  });

  it("uses an empty source set to mean all environments", () => {
    const selected = toggleSourceFilter(new Set(), "wsl");
    expect([...selected]).toEqual(["wsl"]);
    expect(toggleSourceFilter(selected, "wsl").size).toBe(0);
  });

  it("can hide rows whose port or protocol is unavailable", () => {
    const withoutListener = { ...row, port: null, protocol: null };
    expect(filterPortProcessRows([withoutListener], {
      category: "all",
      conflictsOnly: false,
      listeningOnly: true,
      query: "",
      sources: new Set(),
    })).toHaveLength(0);
    expect(filterPortProcessRows([withoutListener], {
      category: "all",
      conflictsOnly: false,
      listeningOnly: false,
      query: "",
      sources: new Set(),
    })).toHaveLength(1);
  });

  it("keeps listener and website state separate", () => {
    expect(serviceStatusLabel(row)).toBe("HTTP 200 · 42 ms");
    expect(serviceStatusDetail(row)).toBe("端口监听 · 网站探测");
    expect(serviceStatusLabel({ ...row, localUrl: null })).toBe("Vite 开发服务器");
    expect(serviceStatusDetail({ ...row, localUrl: null })).toBe("端口正在监听");
    expect(serviceStatusDetail({ ...row, localUrl: null, serviceName: null })).toBeNull();
    expect(serviceStatusLabel({ ...row, port: null, protocol: null })).toBe("未监听端口");
  });

  it("polls only while the main or split pane is visible", () => {
    expect(isPortProcessPageVisible("/system/ports", null, true)).toBe(true);
    expect(isPortProcessPageVisible("/terminal", "/system/ports", true)).toBe(true);
    expect(isPortProcessPageVisible("/system/ports", null, false)).toBe(false);
    expect(isPortProcessPageVisible("/settings/general", "/system/ports", true)).toBe(false);
  });
});
