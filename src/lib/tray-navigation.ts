import { taskCompletionDestination } from "./task-completion-navigation";

export const trayNavigationKey = "aier.tray.pending";

export function trayDestination(action: string | null) {
  if (action === "settings") return "/settings";
  if (action === "new") return "/ai/chat?trayNew=1";
  const conversationId = action?.match(/^conversation:([a-zA-Z0-9_:-]+)$/)?.[1];
  return conversationId ? taskCompletionDestination({ kind: "agent", conversationId }) : null;
}

// A hibernated main window consumes the same pending action on mount.
export function listenTrayNavigation(navigate: (destination: string) => void) {
  function consume() {
    const action = localStorage.getItem(trayNavigationKey);
    if (!action) return;
    localStorage.removeItem(trayNavigationKey);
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
