import { create } from "zustand";
import { toast } from "sonner";

const storageKey = "developer-toolbox.knowledge-preferences";

export function parseKnowledgePins(value: unknown): string[] {
  if (!value || typeof value !== "object") return [];
  const data = value as Record<string, unknown>;
  if (data.version !== 1 || Object.keys(data).some((key) => key !== "version" && key !== "pinnedIds")
    || !Array.isArray(data.pinnedIds) || data.pinnedIds.length > 256
    || !data.pinnedIds.every((id): id is string => typeof id === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/iu.test(id))
    || new Set(data.pinnedIds).size !== data.pinnedIds.length) return [];
  return [...data.pinnedIds];
}

function readPins(): string[] {
  try {
    const raw = localStorage.getItem(storageKey);
    return parseKnowledgePins(raw && raw.length <= 12000 ? JSON.parse(raw) as unknown : null);
  } catch { return []; }
}

export const useKnowledgePreferences = create<{
  pinnedIds: string[];
  setPinnedIds: (ids: string[]) => void;
}>((set) => ({
  pinnedIds: readPins(),
  setPinnedIds: (ids) => {
    const pinnedIds = parseKnowledgePins({ version: 1, pinnedIds: ids });
    // A single atomic replacement keeps this bounded UI preference recoverable.
    try { localStorage.setItem(storageKey, JSON.stringify({ version: 1, pinnedIds })); }
    catch { toast.warning("置顶偏好暂未保存", { description: "本次操作仍有效，重启后可能恢复。" }); }
    set({ pinnedIds });
  },
}));
