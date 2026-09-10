import { create } from "zustand";
import { maxAgentMcpTools } from "../lib/agent-limits";

const storageKey = "developer-toolbox.agent-preferences";
type AgentPreferences = { version: 1; mcpPluginIds: string[] };

export function parseAgentPreferences(value: unknown): AgentPreferences {
  const empty: AgentPreferences = { version: 1, mcpPluginIds: [] };
  if (typeof value !== "object" || value === null) return empty;
  const data = value as Record<string, unknown>;
  // Each selected service needs at least one tool slot. Store non-sensitive IDs only.
  if (data.version !== 1 || Object.keys(data).some((key) => key !== "version" && key !== "mcpPluginIds")
    || !Array.isArray(data.mcpPluginIds) || data.mcpPluginIds.length > maxAgentMcpTools
    || !data.mcpPluginIds.every((id): id is string => typeof id === "string" && /^[a-zA-Z0-9_-]{1,128}$/.test(id))
    || new Set(data.mcpPluginIds).size !== data.mcpPluginIds.length) return empty;
  return { version: 1, mcpPluginIds: [...data.mcpPluginIds] };
}

function readPreferences(): AgentPreferences {
  try {
    const raw = localStorage.getItem(storageKey);
    return parseAgentPreferences(raw && raw.length <= 8192 ? JSON.parse(raw) as unknown : null);
  } catch {
    return parseAgentPreferences(null);
  }
}

export const useAgentPreferences = create<AgentPreferences & {
  setMcpPluginIds: (ids: string[]) => void;
}>((set) => ({
  ...readPreferences(),
  setMcpPluginIds: (ids) => {
    const preferences = parseAgentPreferences({ version: 1, mcpPluginIds: ids });
    try {
      // setItem atomically replaces this versioned preference; invalid data recovers to defaults.
      localStorage.setItem(storageKey, JSON.stringify(preferences));
    } catch {
      // Storage may be unavailable; retain the selection across conversations in memory.
    }
    set(preferences);
  },
}));
