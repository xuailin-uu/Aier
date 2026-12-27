import { commands, type SideBrowserAction, type SideBrowserLocation } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";

type Update = {
  tabId: string;
  action: SideBrowserAction;
  failed?: (error: unknown) => void;
};

// A future show may be superseded while WebView2 creates the current controller.
// Keep its release separate so a skipped tab never leaves the current HWND visible.
const locations = new Map<string, SideBrowserLocation | null>();
let pending: Update | null = null;
let release: Update | null = null;
let nativeTab: string | null = null;
let updating = false;

export function registerSideBrowserTab(tabId: string) {
  locations.set(tabId, null);
  return () => { locations.delete(tabId); };
}

export function updateSideBrowser(next: Update) {
  if (next.action.kind === "show") {
    pending = next;
    if (release?.tabId === next.tabId) release = null;
  } else {
    if (pending?.tabId === next.tabId) pending = null;
    if (release?.tabId !== nativeTab || (nativeTab === next.tabId && release?.action.kind !== "close")) {
      release = next;
    }
  }
  if (updating) return;
  updating = true;
  void applyUpdates();
}

async function applyUpdates() {
  while (pending || release) {
    const update = pending ?? release;
    if (!update) break;
    const { tabId, action, failed } = update;
    pending = null;
    release = null;
    if (action.kind === "show") nativeTab = tabId;
    const saved = locations.get(tabId);
    const request = action.kind === "show" && saved?.requestedUrl === action.url && saved.revision === action.revision
      ? { ...action, resumeUrl: saved.url }
      : action;
    try {
      const released = await commandData(commands.updateAiSideBrowser(tabId, request));
      if (action.kind === "close" && nativeTab === tabId) nativeTab = null;
      if (action.kind === "show" && locations.has(tabId)) locations.set(tabId, null);
      if (released && locations.has(released.tabId)) locations.set(released.tabId, released);
    } catch (error) {
      failed?.(error);
    }
  }
  updating = false;
}
