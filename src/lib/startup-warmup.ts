import type { QueryClient } from "@tanstack/react-query";
import { preloadPortProcesses } from "../features/port-processes/preload";

// Start one asynchronous snapshot alongside shell rendering. Waiting for paint
// leaves an avoidable gap when the user immediately opens the port page.
// No page mount or polling; native slots, timeouts and ownership stay unchanged.
export function scheduleStartupWarmup(client: QueryClient): () => void {
  let disposed = false;
  queueMicrotask(() => {
    if (!disposed) void preloadPortProcesses(client).catch(() => undefined);
  });
  return () => {
    if (disposed) return;
    disposed = true;
    const key = ["port-processes"] as const;
    if (client.getQueryCache().find({ queryKey: key, exact: true })?.getObserversCount() === 0) {
      void client.cancelQueries({ queryKey: key, exact: true });
    }
  };
}
