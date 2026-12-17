import type { FileSearchEngine } from "../../lib/ipc/bindings";

const storageKey = "developer-toolbox.file-search-engine";
const defaultEngine: FileSearchEngine = "native";

export function readFileSearchEngine(): FileSearchEngine {
  try {
    const raw = localStorage.getItem(storageKey);
    if (!raw) return defaultEngine;
    const value: unknown = JSON.parse(raw);
    if (
      typeof value === "object" && value !== null && Object.keys(value).length === 2 &&
      "version" in value && value.version === 1 &&
      "engine" in value && (value.engine === "native" || value.engine === "everything")
    ) {
      return value.engine;
    }
  } catch {
    // Storage may be unavailable or contain a damaged preference.
  }
  return defaultEngine;
}

export function saveFileSearchEngine(engine: FileSearchEngine) {
  localStorage.setItem(storageKey, JSON.stringify({ version: 1, engine }));
}
