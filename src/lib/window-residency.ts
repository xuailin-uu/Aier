import { useCallback, useEffect, useRef } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { commands, events, type WindowReport, type WindowResources } from "./ipc/bindings";
import {
  cancelWorkspaceResume, confirmWorkspaceResume, getWorkspaceResourceCounts, getWorkspaceResumeGeneration, isWorkspaceResumeReady, unreadWorkspaceGeneration,
  prepareResume, setNativeWindowVisible, subscribeWorkspaceResources,
} from "./workspace-resources";
import { getWindowOwnerId } from "./window-close-guard";
import { isSettingsPath } from "./workspace-navigation";

declare global {
  interface Window {
    __toolboxResumeGeneration?: string;
    __toolboxDraftPending?: boolean;
  }
}

type Hidden = {
  id: string;
  generation: string;
  revision: number;
  last?: string | undefined;
  review?: number | undefined;
  dirty: boolean;
  sending: boolean;
};

type Reporter = (token: string, report: WindowReport) => Promise<boolean>;

// One in flight plus one coalesced reread. Never queue a past approval behind
// a slow IPC. Native rechecks the generation and asks for a fresh read at expiry.
export function createWindowReporter(read: (generation: string, id: string) => WindowResources, report: Reporter) {
  let current: Hidden | undefined;
  async function flush(h: Hidden) {
    if (h.sending) return;
    h.sending = true;
    try {
      while (current === h && h.dirty) {
        h.dirty = false;
        const resources = read(h.generation, h.id);
        const key = JSON.stringify(resources);
        const review = h.review;
        h.review = undefined;
        if (h.last === key && review === undefined) continue;
        if (h.revision >= 0xffffffff) return;
        const accepted = await report(h.id, {
          generation: h.generation, revision: ++h.revision, review: review ?? null, resources,
        });
        if (!accepted) {
          if (current === h) current = undefined;
          return;
        }
        h.last = key;
      }
    } catch {
      // A missing report can only retain this window. A later ownership change
      // or native review will read the current state again.
      h.last = undefined;
    } finally {
      h.sending = false;
      if (current === h && h.dirty) void flush(h);
    }
  }
  function changed() {
    if (!current) return;
    current.dirty = true;
    void flush(current);
  }
  return {
    begin(id: string, generation: string) {
      current = { id, generation, revision: 0, dirty: false, sending: false };
      changed();
    },
    changed,
    review(generation: string, revision: number) {
      if (current?.generation !== generation || revision > current.revision) return;
      current.review = revision;
      changed();
    },
    stop() { current = undefined; },
  };
}

// The browser receipt is consumed synchronously. Keep its generation until
// the host acknowledges it, so a transient IPC error can be retried on the
// next resource or activation event without a polling loop.
export function createDraftExitReceipt(
  owner: () => string | null,
  take: (id: string, generation: string) => Promise<boolean>,
  show: (id: string) => void,
) {
  let receipt: { id: string; generation: string; sent: boolean } | null = null;
  return (generation: string | null) => {
    const id = owner();
    if (!id) return;
    if (generation && (receipt?.generation !== generation || receipt.id !== id)) {
      receipt = { id, generation, sent: false };
    }
    const current = receipt;
    if (!current || current.id !== id || current.sent) return;
    current.sent = true;
    void take(id, current.generation).then(pending => {
      if (pending && receipt === current && owner() === id) show(id);
    }, () => { current.sent = false; });
  };
}

export function useWindowResidency(
  path: () => string, clear: () => boolean, attached = false, onDraftExit?: (id: string) => void,
) {
  const draftExit = useRef(onDraftExit);
  draftExit.current = onDraftExit;
  const acknowledge = useRef<ReturnType<typeof createDraftExitReceipt> | null>(null);
  if (!acknowledge.current) {
    acknowledge.current = createDraftExitReceipt(getWindowOwnerId, async (id, generation) => {
      const result = await commands.takeDeferredDraftExit(id, generation);
      if (result.status === "error") throw result.error;
      return result.data;
    }, id => draftExit.current?.(id));
  }
  const confirm = useCallback(() => {
    const unread = unreadWorkspaceGeneration();
    if (!unread && !isWorkspaceResumeReady()) return;
    const generation = unread ?? getWorkspaceResumeGeneration();
    if (!unread && !confirmWorkspaceResume()) return;
    // An unread record remains in the host behind the provider's explicit guard.
    if (isTauri()) acknowledge.current?.(generation);
  }, []);
  const status = useRef({ path, clear, composing: false, attached });
  status.current.path = path;
  status.current.clear = clear;
  status.current.attached = attached;
  const reporter = useRef<ReturnType<typeof createWindowReporter> | null>(null);
  const epoch = useRef(0);
  if (!reporter.current) {
    reporter.current = createWindowReporter((generation, id) => {
      const { path, clear, composing } = status.current;
      const route = path();
      const guarded = !clear();
      const prepared = !guarded && !composing && prepareResume(route, generation, id);
      return { ...getWorkspaceResourceCounts(), guarded, composing, prepared, settings: isSettingsPath(route) };
    }, async (id, report) => {
      const result = await commands.reportWindowResidency(id, report);
      if (result.status === "error") throw result.error;
      return result.data;
    });
  }

  useEffect(() => {
    if (attached) confirm();
  }, [attached, confirm]);

  useEffect(() => {
    if (!isTauri()) return;
    const watch = reporter.current!;
    let disposed = false;
    const refresh = () => {
      if (status.current.attached) confirm();
      watch.changed();
    };
    const onCompose = () => { status.current.composing = true; refresh(); };
    const endCompose = () => { status.current.composing = false; queueMicrotask(refresh); };
    document.addEventListener("compositionstart", onCompose, true);
    document.addEventListener("compositionend", endCompose, true);
    const unsubscribe = subscribeWorkspaceResources(refresh);
    const listener = events.windowResidencyChanged.listen(({ payload }) => {
      if (disposed) return;
      if (payload.kind === "review") {
        watch.review(payload.generation, payload.revision);
      } else if (payload.kind === "minimized") {
        setNativeWindowVisible(false);
      } else {
        epoch.current++;
        watch.stop();
        cancelWorkspaceResume();
        setNativeWindowVisible(true);
        if (status.current.attached) confirm();
      }
    });
    void listener.catch(() => undefined);
    return () => {
      disposed = true;
      epoch.current++;
      watch.stop();
      document.removeEventListener("compositionstart", onCompose, true);
      document.removeEventListener("compositionend", endCompose, true);
      unsubscribe();
      void listener.then(stop => stop()).catch(() => undefined);
    };
  }, [confirm]);

  return useCallback(async (token: string) => {
    const before = epoch.current;
    const result = await commands.hideForAiSchedules(token);
    if (result.status === "error") throw result.error;
    const { generation, hidden } = result.data;
    if (before === epoch.current && hidden && generation) {
      setNativeWindowVisible(false);
      reporter.current?.begin(token, generation);
    }
    return result.data;
  }, []);
}

