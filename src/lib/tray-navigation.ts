import type { TrayActivation, TrayDestination } from "./ipc/bindings";
import { taskCompletionDestination } from "./task-completion-navigation";

export const trayNavigationKey = "aier.tray.pending";

export function trayDestination(action: string | null) {
  if (action === "settings") return "/settings";
  if (action === "new") return "/ai/chat?trayNew=1";
  const conversationId = action?.match(/^conversation:([a-zA-Z0-9_:-]+)$/)?.[1];
  return conversationId ? taskCompletionDestination({ kind: "agent", conversationId }) : null;
}

export function nativeTrayDestination(destination: TrayDestination): string {
  switch (destination.kind) {
    case "completion": return taskCompletionDestination(destination.completion.target);
    case "new": return "/ai/chat?trayNew=1";
    case "settings": return "/settings";
    case "conversation": return taskCompletionDestination({ kind: "agent", conversationId: destination.conversationId });
  }
}

// Consume a pending action left by the older WebView menu on upgrade.
export function listenTrayNavigation(navigate: (destination: string) => void) {
  function consume() {
    let action: string | null;
    try {
      action = localStorage.getItem(trayNavigationKey);
      if (!action) return;
      localStorage.removeItem(trayNavigationKey);
    } catch { return; }
    const destination = trayDestination(action);
    if (destination) navigate(destination);
  }
  function onStorage(event: StorageEvent) {
    if (event.key === trayNavigationKey) consume();
  }
  window.addEventListener("storage", onStorage);
  consume();
  return () => window.removeEventListener("storage", onStorage);
}

// The tray event and the Windows notification event both mean "pull".
// There is one in-flight read or navigation. A signal during a read is
// remembered even if that read returns an empty queue.
export function observeTrayActivations({
  next, ready, handle, failed, acknowledgement, hold,
}: {
  next: (acknowledgedId: string | null) => Promise<TrayActivation | null>;
  ready: () => boolean;
  handle: (item: TrayActivation) => Promise<void>;
  failed: () => void;
  hold?: () => () => void;
  acknowledgement: { current: string | null };
}) {
  let requested = false;
  let reading = false;
  let disposed = false;
  // The navigation may have created a conversation. Do not let an expected
  // WebView release separate that action from its idempotent host receipt.
  let release: (() => void) | undefined;
  const canRead = () => acknowledgement.current !== null || ready();
  async function drain() {
    if (reading || disposed || !requested || !canRead()) return;
    reading = true;
    try {
      while (requested && !disposed && canRead()) {
        requested = false;
        const current = await next(acknowledgement.current);
        if (disposed) return;
        if (current && current.id === acknowledgement.current) {
          throw new Error("宿主未确认上一条导航");
        }
        acknowledgement.current = null;
        release?.();
        release = undefined;
        if (!current) continue;
        requested = true;
        if (!ready()) return;
        release = hold?.();
        await handle(current);
        acknowledgement.current = current.id;
      }
    } catch {
      // Keep an uncertain ACK for the next wake. Re-sending the same ID is
      // idempotent even if the earlier response, rather than its request, was lost.
      requested = false;
      if (!disposed) failed();
    } finally {
      if (!acknowledgement.current) {
        release?.();
        release = undefined;
      }
      reading = false;
    }
  }
  return {
    wake() { requested = true; void drain(); },
    resume() { void drain(); },
    dispose() { disposed = true; release?.(); release = undefined; },
  };
}

// MemoryRouter's navigate() returns before lazy pages have mounted. Keep
// just one route receipt. A later explicit route supersedes the old intent.
type RouteReceipt = {
  id: string;
  target: string;
  key?: string;
  started: boolean;
  finish: () => void;
};
let route: RouteReceipt | undefined;

export function navigateTrayRoute(id: string, target: string, navigate: () => void) {
  return new Promise<void>((resolve, reject) => {
    route = { id, target, started: false, finish: resolve };
    try { navigate(); }
    catch (error) { route = undefined; reject(error); }
  });
}

export function commitTrayRoute(key: string, path: string) {
  if (!route) return;
  if (route.target === path && path.startsWith("/ai/chat?") && (!route.key || route.key === key)) {
    route.key = key;
    return;
  }
  settleTrayRoute();
}

export function isPendingTrayRoute(state: unknown, key: string) {
  return !!route && route.key === key && !!state && typeof state === "object"
    && "trayActivation" in state && route.id === state.trayActivation;
}

export function claimTrayNewChat(state: unknown) {
  // A MemoryRouter history entry can outlive the lazy chat page. An old
  // native action must never create another chat after a remount or Back.
  if (!state || typeof state !== "object" || !("trayActivation" in state)) return true;
  if (!route || route.id !== state.trayActivation || route.started) return false;
  route.started = true;
  return true;
}

export function settleTrayRoute(key?: string) {
  if (!route || (key !== undefined && key !== route.key)) return;
  route.finish();
  route = undefined;
}
