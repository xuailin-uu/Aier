import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { maxAgentMcpConnections } from "../lib/agent-limits";

const key = "developer-toolbox.agent-preferences";
let storage: Map<string, string>;

beforeEach(() => {
  vi.resetModules();
  storage = new Map();
  vi.stubGlobal("localStorage", {
    getItem: (name: string) => storage.get(name) ?? null,
    setItem: (name: string, value: string) => storage.set(name, value),
  });
});
afterEach(() => vi.unstubAllGlobals());

describe("Agent 偏好持久化", () => {
  it("不同会话共用选择，重新加载后恢复，清空也持久化", async () => {
    const { useAgentPreferences } = await import("./agent-preferences");
    useAgentPreferences.getState().setMcpPluginIds(["service-a", "service-b", "service-c"]);
    expect(useAgentPreferences.getState().mcpPluginIds).toEqual(["service-a", "service-b", "service-c"]);
    vi.resetModules();
    const reloaded = (await import("./agent-preferences")).useAgentPreferences;
    expect(reloaded.getState().mcpPluginIds).toEqual(["service-a", "service-b", "service-c"]);
    reloaded.getState().setMcpPluginIds([]);
    vi.resetModules();
    expect((await import("./agent-preferences")).useAgentPreferences.getState().mcpPluginIds).toEqual([]);
  });

  it("未知版本、未知字段、重复和非法 ID 恢复为空选择", async () => {
    const { parseAgentPreferences } = await import("./agent-preferences");
    const overCapacity = Array.from({ length: maxAgentMcpConnections + 1 }, (_, index) => `service-${index}`);
    for (const value of [null, { version: 2, mcpPluginIds: ["a"] },
      { version: 1, mcpPluginIds: ["a"], extra: true },
      ...[["a", "a"], [""], [4], ["x".repeat(129)]].map((mcpPluginIds) => ({ version: 1, mcpPluginIds }))]) {
      expect(parseAgentPreferences(value)).toEqual({ version: 1, mcpPluginIds: [], commandPermission: "askApproval" });
    }
    expect(parseAgentPreferences({ version: 1, mcpPluginIds: overCapacity }).mcpPluginIds).toEqual(overCapacity);
  });

  it("损坏存储不会阻断页面，后续选择可覆盖恢复", async () => {
    storage.set(key, "{broken");
    const { useAgentPreferences } = await import("./agent-preferences");
    expect(useAgentPreferences.getState().mcpPluginIds).toEqual([]);
    useAgentPreferences.getState().setMcpPluginIds(["service-a"]);
    expect(JSON.parse(storage.get(key)!)).toEqual({ version: 1, mcpPluginIds: ["service-a"], commandPermission: "askApproval" });
  });

  it("保存明确选择的权限模式，保留旧版 MCP 偏好且能切回审批", async () => {
    storage.set(key, JSON.stringify({ version: 1, mcpPluginIds: ["old-service"] }));
    const { useAgentPreferences } = await import("./agent-preferences");
    expect(useAgentPreferences.getState().commandPermission).toBe("askApproval");
    const ids = useAgentPreferences.getState().mcpPluginIds;
    useAgentPreferences.getState().setCommandPermission("fullAccess");
    expect(useAgentPreferences.getState().mcpPluginIds).toBe(ids);
    vi.resetModules();
    const reloaded = (await import("./agent-preferences")).useAgentPreferences;
    expect(reloaded.getState().commandPermission).toBe("fullAccess");
    reloaded.getState().setMcpPluginIds(["new-service"]);
    expect(reloaded.getState().commandPermission).toBe("fullAccess");
    reloaded.getState().setCommandPermission("askApproval");
    vi.resetModules();
    expect((await import("./agent-preferences")).useAgentPreferences.getState().commandPermission).toBe("askApproval");
  });

  it("非法权限值恢复为需要审批，保留有效 MCP 选择", async () => {
    const { parseAgentPreferences } = await import("./agent-preferences");
    expect(parseAgentPreferences({ version: 1, mcpPluginIds: ["service-a"], commandPermission: true }))
      .toEqual({ version: 1, mcpPluginIds: ["service-a"], commandPermission: "askApproval" });
  });

  it("存储写入失败时当前应用仍记住选择", async () => {
    vi.stubGlobal("localStorage", {
      getItem: () => { throw new Error("unavailable"); },
      setItem: () => { throw new Error("unavailable"); },
    });
    const { useAgentPreferences } = await import("./agent-preferences");
    useAgentPreferences.getState().setMcpPluginIds(["service-a"]);
    expect(useAgentPreferences.getState().mcpPluginIds).toEqual(["service-a"]);
  });
});
