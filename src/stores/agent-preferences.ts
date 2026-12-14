import { create } from "zustand";
import { maxAgentMcpTools } from "../lib/agent-limits";
import type { AgentCommandPermission } from "../lib/ipc/bindings";

const storageKey = "developer-toolbox.agent-preferences";
type AgentPreferences = {
  version: 1;
  mcpPluginIds: string[];
  commandPermission: AgentCommandPermission;
};

export function parseAgentPreferences(value: unknown): AgentPreferences {
  const empty: AgentPreferences = { version: 1, mcpPluginIds: [], commandPermission: "askApproval" };
  if (typeof value !== "object" || value === null) return empty;
  const data = value as Record<string, unknown>;
  // Each selected service needs at least one tool slot. Store non-sensitive IDs only.
  if (data.version !== 1 || Object.keys(data).some((key) => key !== "version" && key !== "mcpPluginIds" && key !== "commandPermission")
    || !Array.isArray(data.mcpPluginIds) || data.mcpPluginIds.length > maxAgentMcpTools
    || !data.mcpPluginIds.every((id): id is string => typeof id === "string" && /^[a-zA-Z0-9_-]{1,128}$/.test(id))
    || new Set(data.mcpPluginIds).size !== data.mcpPluginIds.length) return empty;
  return {
    version: 1,
    mcpPluginIds: [...data.mcpPluginIds],
    commandPermission: data.commandPermission === "fullAccess" ? "fullAccess" : "askApproval",
  };
}

function readPreferences(): AgentPreferences {
  try {
    const raw = localStorage.getItem(storageKey);
    return parseAgentPreferences(raw && raw.length <= 8192 ? JSON.parse(raw) as unknown : null);
  } catch {
    return parseAgentPreferences(null);
  }
}

function persistPreferences(preferences: AgentPreferences): AgentPreferences {
  try {
    localStorage.setItem(storageKey, JSON.stringify(preferences));
  } catch {
    // Keep the selection in the current app session when storage is unavailable.
  }
  return preferences;
}

export const useAgentPreferences = create<AgentPreferences & {
  setMcpPluginIds: (ids: string[]) => void;
  setCommandPermission: (mode: AgentCommandPermission) => void;
}>((set) => ({
  ...readPreferences(),
  setMcpPluginIds: (ids) => set(({ commandPermission }) =>
    persistPreferences(parseAgentPreferences({ version: 1, mcpPluginIds: ids, commandPermission }))),
  setCommandPermission: (mode) => set(({ mcpPluginIds }) =>
    persistPreferences({ version: 1, mcpPluginIds, commandPermission: mode === "fullAccess" ? "fullAccess" : "askApproval" })),
}));
