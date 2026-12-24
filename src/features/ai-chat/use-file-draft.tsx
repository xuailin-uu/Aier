import { useCallback, useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { ConfirmDialog } from "../../components/ui";
import type { AiFileSource } from "../../lib/ipc/bindings";

export type FileDraft = {
  source: AiFileSource;
  directory?: string | undefined;
  name: string;
  original: string;
  revision: string;
  content: string;
  preview: boolean;
  saving?: Promise<void>;
};

// Owned by the companion, so unmounting an editor never drops a draft.
export function createDraftStore() {
  const drafts = new Map<string, FileDraft>();
  const listeners = new Set<() => void>();
  const subscribe = (notify: () => void) => {
    listeners.add(notify);
    return () => { listeners.delete(notify); };
  };
  const forKey = (key: string) => ({
    subscribe,
    get: () => drafts.get(key) ?? null,
    update: (next: FileDraft | null) => {
      if (next) drafts.set(key, next);
      else drafts.delete(key);
      listeners.forEach(notify => notify());
    },
  });
  return {
    ...forKey("reply"), forKey,
    entries: () => Array.from(drafts.entries()),
    dirty: () => drafts.size > 0,
    clear: () => { drafts.clear(); listeners.forEach(notify => notify()); },
  };
}

export function useFileDraft() {
  const [store] = useState(createDraftStore);
  const dirty = useSyncExternalStore(store.subscribe, store.dirty, store.dirty);
  const [pending, setPending] = useState<{ proceed: () => void; names: string; keys: string[] } | null>(null);
  const leave = useCallback((proceed: () => void, key?: string | ((id: string) => boolean)) => {
    const targets = store.entries().filter(([id]) => typeof key === "function" ? key(id) : key === undefined || key === id);
    if (targets.some(([, draft]) => draft.saving)) toast.info("正在保存文件，请稍后重试");
    else if (targets.length) setPending({
      proceed, keys: targets.map(([id]) => id), names: targets.map(([, draft]) => draft.name).join("、"),
    });
    else proceed();
  }, [store]);
  useProtectWorkspace("/ai/chat", () => {
    if (!store.dirty()) return null;
    return {
      description: store.entries().map(([, draft]) => draft.name).join("、") + " 有未保存的修改。",
      preserveOnNavigate: true,
      save: async () => { await Promise.all(store.entries().map(([, draft]) => draft.saving)); },
      discard: store.clear,
    };
  });
  const dialog = <ConfirmDialog open={!!pending} title="放弃未保存的修改？"
    description={pending?.names + " 的修改尚未保存，继续会丢失这些修改。"}
    confirmLabel="放弃修改" onOpenChange={open => { if (!open) setPending(null); }}
    onConfirm={() => {
      pending?.keys.forEach(key => store.forKey(key).update(null));
      setPending(null);
      pending?.proceed();
    }} />;
  return { ...store, dirty, leave, dialog };
}

export type FileDraftSlot = ReturnType<typeof useFileDraft>;
export type FileDraftPort = ReturnType<FileDraftSlot["forKey"]>;
