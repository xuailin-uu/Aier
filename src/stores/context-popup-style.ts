import { useSyncExternalStore } from "react";

export type ContextPopupStyle = "default" | "colorful";

const storageKey = "developer-toolbox.context-popup-style";
const changeEvent = "context-popup-style-changed";

export function isContextPopupStyle(value: unknown): value is ContextPopupStyle {
  return value === "default" || value === "colorful";
}

export function readContextPopupStyle(): ContextPopupStyle {
  try {
    const raw = localStorage.getItem(storageKey);
    if (!raw || raw.length > 128) return "default";
    const data: unknown = JSON.parse(raw);
    if (typeof data === "object" && data !== null && Object.keys(data).length === 2
      && "version" in data && data.version === 1 && "style" in data && isContextPopupStyle(data.style)) {
      return data.style;
    }
  } catch {
    // Unavailable storage or a damaged preference uses the original appearance.
  }
  return "default";
}

export function saveContextPopupStyle(style: ContextPopupStyle) {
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

export function useContextPopupStyle() {
  return useSyncExternalStore(subscribe, readContextPopupStyle, () => "default" as const);
}
