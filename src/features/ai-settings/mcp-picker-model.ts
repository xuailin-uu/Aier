import type { McpPluginSummary } from "../../lib/ipc/bindings";
import { maxAgentMcpTools } from "../../lib/agent-limits";

export const maxSelectedMcpTools = maxAgentMcpTools;
export const mcpPickerQueryKey = ["mcp-plugins", "picker", "enabled"] as const;

export type McpPickerCategory = "all" | "local" | "remote";

export function filterMcpPlugins(
  plugins: readonly McpPluginSummary[],
  query: string,
  category: McpPickerCategory,
): McpPluginSummary[] {
  const search = query.trim().toLocaleLowerCase("zh-CN");
  return plugins.filter((plugin) => {
    if (!plugin.enabled) return false;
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
  if (!plugin.enabled) return "此服务已停用，请到设置中管理";
  if (plugin.toolCount === 0) return "此服务尚未提供可调用工具";
  const toolCount = plugins.reduce(
    (count, item) => count + (selectedIds.includes(item.id) ? item.toolCount : 0), 0,
  );
  return toolCount + plugin.toolCount > maxSelectedMcpTools
    ? `所选服务最多提供 ${maxSelectedMcpTools} 个 MCP 工具`
    : null;
}
