import { create } from "zustand";
import type { ReplyFileTarget } from "../lib/ipc/bindings";

const storageKey = "developer-toolbox.chat-preferences";
export type ChatPreferences = {
  fileTarget: ReplyFileTarget;
  linkTarget: "preview" | "browser";
  predictions: boolean;
  showContext: boolean;
  sendKey: "enter" | "ctrlEnter";
};

const defaults: ChatPreferences = {
  fileTarget: "preview", linkTarget: "preview", predictions: false, showContext: true, sendKey: "enter",
};

export function parseChatPreferences(raw: string | null): ChatPreferences {
  try {
    if (!raw || raw.length > 512) return defaults;
    const value: unknown = JSON.parse(raw);
    if (!value || typeof value !== "object" || !("version" in value) || (value.version !== 1 && value.version !== 2)
      || Object.keys(value).length !== (value.version === 1 ? 5 : 6)
      || !("sendKey" in value) || (value.sendKey !== "enter" && value.sendKey !== "ctrlEnter")
      || !("fileTarget" in value) || (value.fileTarget !== "fileExplorer" && value.fileTarget !== "defaultApp" && !(value.version === 2 && value.fileTarget === "preview"))
      || !("predictions" in value) || typeof value.predictions !== "boolean"
      || !("showContext" in value) || typeof value.showContext !== "boolean") return defaults;
    const { sendKey, fileTarget, predictions, showContext } = value;
    const linkTarget = value.version === 1 ? "preview" : "linkTarget" in value ? value.linkTarget : null;
    if (linkTarget !== "preview" && linkTarget !== "browser") return defaults;
    return { sendKey, fileTarget, linkTarget, predictions, showContext };
  } catch { return defaults; }
}

function initialPreferences() {
  try { return parseChatPreferences(localStorage.getItem(storageKey)); }
  catch { return defaults; }
}

export const useChatPreferences = create<ChatPreferences>(() => initialPreferences());

export function saveChatPreference(patch: Partial<ChatPreferences>) {
  const next = { ...useChatPreferences.getState(), ...patch };
  localStorage.setItem(storageKey, JSON.stringify({ version: 2, ...next }));
  useChatPreferences.setState(next);
}

// Suggestions can outlive the settings panel while the conversation stays mounted.
export const memoryPreferencesChanged = "developer-toolbox:memory-preferences-changed";
