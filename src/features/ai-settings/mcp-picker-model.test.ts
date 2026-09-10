import { describe, expect, it } from "vitest";
import type { McpPluginSummary } from "../../lib/ipc/bindings";
import { filterMcpPlugins, mcpSelectionBlockReason } from "./mcp-picker-model";

function plugin(id: string, options: Partial<McpPluginSummary> = {}): McpPluginSummary {
  return {
    id, name: id, canonicalName: id, marketIdentifier: id, description: "", icon: null,
    source: "curated", version: "1.0.0", installKind: "remote", transport: "streamableHttp",
    enabled: true, testStatus: "healthy", lastTestedAt: null, lastLatencyMs: null,
    toolCount: 1, installedAt: "2026-09-09T00:00:00Z",
    updatedAt: "2026-09-09T00:00:00Z", ...options,
  };
}

describe("MCP selection", () => {
  it("combines deployment category with case-insensitive name and description search", () => {
    const plugins = [plugin("search", { name: "Search", description: "网页搜索" }),
      plugin("files", { installKind: "npm", transport: "stdio", description: "本地搜索" })];
    expect(filterMcpPlugins(plugins, " 搜索 ", "local").map((item) => item.id)).toEqual(["files"]);
    expect(filterMcpPlugins(plugins, "SEARCH", "remote").map((item) => item.id)).toEqual(["search"]);
    expect(filterMcpPlugins(plugins, "missing", "all")).toEqual([]);
  });

  it("allows multiple enabled services and deselection even when a selection is stale", () => {
    const first = plugin("first");
    const second = plugin("second");
    expect(mcpSelectionBlockReason(second, [first.id], [first, second])).toBeNull();
    expect(mcpSelectionBlockReason({ ...first, enabled: false }, [first.id], [first])).toBeNull();
    expect(mcpSelectionBlockReason({ ...second, enabled: false }, [], [second])).toBe("请先启用此服务");
  });

  it("enforces connection and aggregate tool budgets without silently dropping services", () => {
    const first = plugin("first", { toolCount: 25 });
    const second = plugin("second", { toolCount: 7 });
    expect(mcpSelectionBlockReason(second, [first.id], [first, second])).toContain("31");
    expect(mcpSelectionBlockReason(plugin("third"), [first.id, second.id], [first, second])).toContain("2");
    expect(mcpSelectionBlockReason(plugin("empty", { toolCount: 0 }), [], [])).toContain("尚未提供");
  });
});
