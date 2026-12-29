import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { commands, type AiChatView, type AiSideSession, type AiSideTab, type AiCreationViewPosition, type AiTeamViewPosition } from "../../lib/ipc/bindings";
import { getWindowOwnerId, subscribeWindowOwner } from "../../lib/window-close-guard";
import { hasWorkspaceDraft, subscribeWorkspaceResources, useWorkspaceLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { AppCommandError, commandData, errorMessage } from "../local-terminal/ipc";
import { agentMessageQueue } from "./agent-message-queue";
import { createCompanionTab, emptyCompanionTab, type CompanionTab, type CompanionTabs } from "./companion-panel-model";

export type SideOwner = {
  snapshot: () => AiSideSession | null;
  close: () => Promise<void>;
};

export type CompanionLocations = {
  teamPosition: AiTeamViewPosition | null;
  creations: AiCreationViewPosition | null;
};

export class SideSessions {
  private readonly active = new Map<string, SideOwner>();
  readonly positions: CompanionLocations;
  constructor(private readonly initial: AiChatView | null) {
    this.positions = { teamPosition: initial?.teamPosition ?? null, creations: initial?.creations ?? null };
  }

  session(id: string) { return this.initial?.tabs.find(tab => tab.id === id)?.session ?? null; }

  restore(): CompanionTabs | null {
    if (!this.initial) return null;
    return { activeTabId: this.initial.activeTabId,
      tabs: this.initial.tabs.map(tab => tab.knowledge
        ? { kind: "knowledge", id: tab.id, title: "知识库证据", knowledge: tab.knowledge }
        : tab.session ? createCompanionTab("chat", tab.id) : emptyCompanionTab(tab.id)) };
  }

  attach(id: string, owner: SideOwner) {
    this.active.set(id, owner);
    return () => { if (this.active.get(id) === owner) this.active.delete(id); };
  }

  snapshot(tabs: readonly CompanionTab[]): AiSideTab[] | null {
    const saved: AiSideTab[] = [];
    for (const tab of tabs) {
      if (tab.kind === "new") saved.push({ id: tab.id, session: null });
      else if (tab.kind === "knowledge") saved.push({ id: tab.id, session: null, knowledge: tab.knowledge });
      else if (tab.kind === "chat") {
        const session = this.active.get(tab.id)?.snapshot();
        if (!session) return null;
        saved.push({ id: tab.id, session });
      } else return null;
    }
    return saved;
  }

  async close(id: string) {
    await this.active.get(id)?.close();
  }
}

// One route instance can have several nested editors. Waiting until commit
// lets the last input, file picker result or question answer settle first.
const blockers = new Set<symbol>();
const listeners = new Set<() => void>();
const notify = () => listeners.forEach(listener => listener());
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  const release = subscribeWorkspaceResources(listener);
  return () => { listeners.delete(listener); release(); };
};
export function useChatOwner(enabled: boolean) {
  useLayoutEffect(() => {
    if (!enabled) return;
    const token = Symbol();
    blockers.add(token);
    notify();
    return () => { blockers.delete(token); notify(); };
  }, [enabled]);
}
// Shared editors, such as team categories, own drafts outside the chat
// snapshot. Keep the original editor until it is saved or explicitly closed.
export const chatBlocked = () => blockers.size > 0 || hasWorkspaceDraft("/ai/chat");

// A native chooser is outside React. Leave the original owner mounted until
// change or cancel. The browser can deactivate the WebView before either one.
export function useChatFileSelection() {
  const [selecting, setSelecting] = useState(false);
  const close = useRef<(() => void) | null>(null);
  useChatOwner(selecting);
  useLayoutEffect(() => () => close.current?.(), []);
  return (input: HTMLInputElement | null) => {
    if (!input || close.current || input.disabled) return;
    function detach() {
      input?.removeEventListener("change", finish);
      input?.removeEventListener("cancel", finish);
      close.current = null;
    }
    function finish() { detach(); setSelecting(false); }
    close.current = detach;
    setSelecting(true);
    input.addEventListener("change", finish);
    input.addEventListener("cancel", finish);
    try { input.click(); }
    catch (error) { finish(); throw error; }
  };
}

let revision = 0;

// Retrying a lost acknowledgement must use the same owner, revision and
// payload. Reading the previous view instead could overwrite unsent messages.
export function createViewTransfer(owner: string, snapshot: AiChatView) {
  const sequence = ++revision;
  return () => commandData(commands.saveAiChatView(owner, sequence, snapshot));
}

export function useChatView() {
  const visible = useWorkspaceVisible();
  const blocked = useSyncExternalStore(subscribe, chatBlocked, chatBlocked);
  const owner = useSyncExternalStore(subscribeWindowOwner, getWindowOwnerId, getWindowOwnerId);
  const [initial, setInitial] = useState<AiChatView | null | undefined>(() => isTauri() ? undefined : null);
  const [saving, setSaving] = useState(false);
  const [parked, setParked] = useState(false);
  const [error, setError] = useState("");
  const retryTransfer = useRef<ReturnType<typeof createViewTransfer> | null>(null);
  const [retry, retryRead] = useState(0);
  const live = useRef(true);
  useLayoutEffect(() => {
    live.current = true;
    return () => { live.current = false; };
  }, []);
  // The commit that removes the pane must run its handoff before the shell
  // can collect it. In-flight composition and modal leases stay independent.
  useWorkspaceLease("/ai/chat", !parked && (initial !== undefined || !error), "consumer");
  useEffect(() => {
    if (!owner || initial !== undefined || saving || (parked && !visible)) return;
    let cancelled = false;
    setParked(false);
    setError("");
    void commandData(commands.readAiChatView(owner)).then(snapshot => {
      if (cancelled) return;
      const rows = snapshot?.queue ?? [];
      agentMessageQueue.reclaim(rows);
      if (rows.some(item => item.status === "uncertain")) {
        toast.warning("部分排队消息的执行结果待核对，已暂停自动发送");
      }
      setInitial(snapshot);
    }).catch(reason => { if (!cancelled) setError(errorMessage(reason)); });
    return () => { cancelled = true; };
  }, [owner, initial, visible, saving, retry, parked]);

  const submit = useCallback(async (send: ReturnType<typeof createViewTransfer>) => {
    retryTransfer.current = null;
    setSaving(true);
    setError("");
    try {
      await send();
      if (!live.current) return;
      setInitial(undefined);
      setParked(true);
      setSaving(false);
    } catch (reason) {
      if (!live.current) return;
      if (reason instanceof AppCommandError && reason.detail.code !== "ai.stale_view") {
        // An explicit pre-commit rejection leaves the original editor in charge.
        agentMessageQueue.thaw();
        setSaving(false);
      } else {
        // Keep every editor and queue claim frozen until the host acknowledges.
        retryTransfer.current = send;
        setError("尚未确认会话交接，请重试。");
      }
    }
  }, []);

  const transfer = useCallback((snapshot: AiChatView) => {
    if (!owner || saving || !live.current) {
      agentMessageQueue.thaw();
      return;
    }
    void submit(createViewTransfer(owner, snapshot));
  }, [owner, saving, submit]);

  return { visible, owner, initial, error, saving, transfer, blocked, retry: () => {
    if (retryTransfer.current) void submit(retryTransfer.current);
    else retryRead(value => value + 1);
  } };
}
