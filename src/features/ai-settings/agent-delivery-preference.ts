import { useSyncExternalStore } from "react";

const storageKey = "developer-toolbox.agent-message-delivery";
const changed = "agent-message-delivery-changed";
export type AgentMessageDelivery = "queue" | "immediate";

export function readAgentMessageDelivery(): AgentMessageDelivery {
  try {
    const raw = localStorage.getItem(storageKey);
    if (raw && raw.length < 100) {
      const data: unknown = JSON.parse(raw);
      if (data && typeof data === "object" && Object.keys(data).length === 2
        && "version" in data && data.version === 1 && "mode" in data && data.mode === "immediate") return "immediate";
    }
  } catch { /* A missing or invalid preference uses the default. */ }
  return "queue";
}

export function saveAgentMessageDelivery(mode: AgentMessageDelivery) {
  localStorage.setItem(storageKey, JSON.stringify({ version: 1, mode }));
  window.dispatchEvent(new Event(changed));
}

function subscribe(listener: () => void) {
  window.addEventListener(changed, listener);
  window.addEventListener("storage", listener);
  return () => {
    window.removeEventListener(changed, listener);
    window.removeEventListener("storage", listener);
  };
}

export function useAgentMessageDelivery() {
  return useSyncExternalStore(subscribe, readAgentMessageDelivery, () => "queue" as const);
}
