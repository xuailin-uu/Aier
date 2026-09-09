import type { McpPluginSummary } from "../../lib/ipc/bindings";

// Match the existing MCP lifecycle slots and the Agent's 32-tool registry
// (one slot belongs to current_datetime). Connections are reused for a turn.
export const maxSelectedMcpPlugins = 2;
export const maxSelectedMcpTools = 31;
export const mcpPickerQueryKey = ["mcp-plugins", "picker"] as const;

export type McpPickerCategory = "all" | "local" | "remote";

export function filterMcpPlugins(
  plugins: readonly McpPluginSummary[],
  query: string,
  category: McpPickerCategory,
): McpPluginSummary[] {
  const search = query.trim().toLocaleLowerCase("zh-CN");
  return plugins.filter((plugin) => {
    if (category === "local" && plugin.installKind === "remote") return false;
    if (category === "remote" && plugin.installKind !== "remote") return false;
    return !search || [plugin.name, plugin.canonicalName, plugin.description]
      .some((value) => value.toLocaleLowerCase("zh-CN").includes(search));
  });
}

export function mcpSelectionBlockReason(
  plugin: McpPluginSummary,
  selectedIds: readonly string[],
  plugins: readonly McpPluginSummary[],
): string | null {
  if (selectedIds.includes(plugin.id)) return null;
  if (!plugin.enabled) return "请先启用此服务";
  if (plugin.toolCount === 0) return "此服务尚未提供可调用工具";
  if (selectedIds.length >= maxSelectedMcpPlugins) return `最多选择 ${maxSelectedMcpPlugins} 个服务`;
  const toolCount = plugins.reduce(
    (count, item) => count + (selectedIds.includes(item.id) ? item.toolCount : 0), 0,
  );
  return toolCount + plugin.toolCount > maxSelectedMcpTools
    ? `所选服务最多提供 ${maxSelectedMcpTools} 个 MCP 工具`
    : null;
}
