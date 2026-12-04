import { useSyncExternalStore } from "react";

export type AgentProcessDisplay = "detailed" | "compact";

const storageKey = "developer-toolbox.agent-process-display";
const changeEvent = "agent-process-display-changed";

export function isAgentProcessDisplay(value: unknown): value is AgentProcessDisplay {
  return value === "detailed" || value === "compact";
}

export function readAgentProcessDisplay(): AgentProcessDisplay {
  try {
    const raw = localStorage.getItem(storageKey);
    if (!raw || raw.length > 128) return "detailed";
    const data: unknown = JSON.parse(raw);
    if (typeof data === "object" && data !== null && Object.keys(data).length === 2
      && "version" in data && data.version === 1 && "style" in data && isAgentProcessDisplay(data.style)) {
      return data.style;
    }
  } catch {
    // Unavailable storage or a damaged preference uses the original appearance.
  }
  return "detailed";
}

export function saveAgentProcessDisplay(style: AgentProcessDisplay) {
  localStorage.setItem(storageKey, JSON.stringify({ version: 1, style }));
  window.dispatchEvent(new Event(changeEvent));
}

function subscribe(listener: () => void) {
  const onStorage = (event: StorageEvent) => {
    if (event.key === storageKey || event.key === null) listener();
  };
  window.addEventListener(changeEvent, listener);
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener(changeEvent, listener);
    window.removeEventListener("storage", onStorage);
  };
}

export function useAgentProcessDisplay() {
  return useSyncExternalStore(subscribe, readAgentProcessDisplay, () => "detailed" as const);
}
