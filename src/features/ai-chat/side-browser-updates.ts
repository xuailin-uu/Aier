import { commands, type SideBrowserAction, type SideBrowserLocation } from "../../lib/ipc/bindings";
import { commandData } from "../local-terminal/ipc";

type Update = {
  tabId: string;
  action: SideBrowserAction;
  failed?: (error: unknown) => void;
};

// Keep only address metadata for open tabs and at most one pending browser update.
const locations = new Map<string, SideBrowserLocation | null>();
let pending: Update | null = null;
let updating = false;

export function registerSideBrowserTab(tabId: string) {
  locations.set(tabId, null);
  return () => { locations.delete(tabId); };
}

export function updateSideBrowser(next: Update) {
  pending = next;
  if (updating) return;
  updating = true;
  void applyUpdates();
}

async function applyUpdates() {
  while (pending) {
    const { tabId, action, failed } = pending;
    pending = null;
    const saved = locations.get(tabId);
    const request = action.kind === "show" && saved?.requestedUrl === action.url && saved.revision === action.revision
      ? { ...action, resumeUrl: saved.url }
      : action;
    try {
      const released = await commandData(commands.updateAiSideBrowser(tabId, request));
      if (action.kind === "show" && locations.has(tabId)) locations.set(tabId, null);
      if (released && locations.has(released.tabId)) locations.set(released.tabId, released);
    } catch (error) {
      failed?.(error);
    }
  }
  updating = false;
}
