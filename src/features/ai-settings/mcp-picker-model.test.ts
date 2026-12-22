import { describe, expect, it } from "vitest";
import type { McpPluginSummary } from "../../lib/ipc/bindings";
import { filterMcpPlugins, mcpSelectionBlockReason } from "./mcp-picker-model";

function plugin(id: string, options: Partial<McpPluginSummary> = {}): McpPluginSummary {
  return {
    id, name: id, canonicalName: id, marketIdentifier: id, description: "", icon: null,
    source: "curated", version: "1.0.0", installKind: "remote", transport: "streamableHttp",
    enabled: true, testStatus: "healthy", lastTestedAt: null, lastLatencyMs: null,
    toolCount: 1, promptCount: 0, resourceCount: 0, resourceTemplateCount: 0,
    installedAt: "2026-09-09T00:00:00Z",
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
    expect(mcpSelectionBlockReason(second, [first.id])).toBeNull();
    expect(mcpSelectionBlockReason({ ...first, enabled: false }, [first.id])).toBeNull();
    expect(mcpSelectionBlockReason({ ...second, enabled: false }, [])).toContain("已停用");
  });

  it("allows selections above the active connection capacity", () => {
    const first = plugin("first", { toolCount: 180 });
    const second = plugin("second", { toolCount: 7 });
    expect(mcpSelectionBlockReason({ ...second, toolCount: 6 }, [first.id])).toBeNull();
    expect(mcpSelectionBlockReason(second, [first.id])).toBeNull();
    const full = Array.from({ length: 186 }, (_, index) => "other-" + index);
    expect(mcpSelectionBlockReason(second, full)).toBeNull();
    const enabled = [plugin("one"), plugin("two"), plugin("three")];
    expect(mcpSelectionBlockReason(enabled[2]!, ["one", "two"])).toBeNull();
    expect(mcpSelectionBlockReason(plugin("empty", { toolCount: 0 }), [])).toContain("尚未提供");
  });

  it("never displays disabled services, even when their names match the search", () => {
    const plugins = [plugin("enabled"), plugin("disabled", { enabled: false })];
    expect(filterMcpPlugins(plugins, "", "all").map((item) => item.id)).toEqual(["enabled"]);
    expect(filterMcpPlugins(plugins, "disabled", "remote")).toEqual([]);
  });
});
