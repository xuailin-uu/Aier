import type { QueryClient } from "@tanstack/react-query";
import { portProcessQueryKey, preloadPortProcesses } from "../features/port-processes/preload";
import { subscribeVisibility, windowVisible } from "./workspace-resources";

export function scheduleStartupWarmup(client: QueryClient, path: string): () => void {
  if (path !== "/system/ports" || !windowVisible()) return () => {};
  let disposed = false;
  const unsubscribe = subscribeVisibility(() => { if (!windowVisible()) stop(); });
  queueMicrotask(() => {
    if (!disposed && windowVisible()) void preloadPortProcesses(client).catch(() => undefined);
  });
  function stop() {
    if (disposed) return;
    disposed = true;
    unsubscribe();
    const query = client.getQueryCache().find({ queryKey: portProcessQueryKey, exact: true });
    if (query && !query.getObserversCount()) void client.cancelQueries({ queryKey: portProcessQueryKey });
  }
  return stop;
}
