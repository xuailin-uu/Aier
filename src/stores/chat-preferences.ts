import { create } from "zustand";
import type { ReplyFileTarget } from "../lib/ipc/bindings";

const storageKey = "developer-toolbox.chat-preferences";
export type ChatPreferences = {
  fileTarget: ReplyFileTarget;
  predictions: boolean;
  showContext: boolean;
  sendKey: "enter" | "ctrlEnter";
};

const defaults: ChatPreferences = {
  fileTarget: "defaultApp", predictions: false, showContext: true, sendKey: "enter",
};

export function parseChatPreferences(raw: string | null): ChatPreferences {
  try {
    if (!raw || raw.length > 512) return defaults;
    const value: unknown = JSON.parse(raw);
    if (!value || typeof value !== "object" || !("version" in value) || value.version !== 1
      || Object.keys(value).length !== 5
      || !("sendKey" in value) || (value.sendKey !== "enter" && value.sendKey !== "ctrlEnter")
      || !("fileTarget" in value) || (value.fileTarget !== "fileExplorer" && value.fileTarget !== "defaultApp")
      || !("predictions" in value) || typeof value.predictions !== "boolean"
      || !("showContext" in value) || typeof value.showContext !== "boolean") return defaults;
    const { sendKey, fileTarget, predictions, showContext } = value;
    return { sendKey, fileTarget, predictions, showContext };
  } catch { return defaults; }
}

function initialPreferences() {
  try { return parseChatPreferences(localStorage.getItem(storageKey)); }
  catch { return defaults; }
}

export const useChatPreferences = create<ChatPreferences>(() => initialPreferences());

export function saveChatPreference(patch: Partial<ChatPreferences>) {
  const next = { ...useChatPreferences.getState(), ...patch };
  localStorage.setItem(storageKey, JSON.stringify({ version: 1, ...next }));
  useChatPreferences.setState(next);
}
