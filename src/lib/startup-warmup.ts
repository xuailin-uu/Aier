import type { QueryClient } from "@tanstack/react-query";
import { preloadPortProcesses } from "../features/port-processes/preload";

// The native Ready task already starts one snapshot. Wait for a real paint
// before copying it across IPC. Navigation and warmup share the query key.
export function scheduleStartupWarmup(client: QueryClient): () => void {
  let disposed = false;
  let idle: number | undefined;
  function run() {
    if (!disposed && !document.hidden) void preloadPortProcesses(client).catch(() => undefined);
  }
  function presented(event: Event) {
    if ((event as CustomEvent).detail?.phase !== "startupPresented") return;
    window.removeEventListener("toolbox-ui-performance-sample", presented);
    if (!document.hidden) idle = window.requestIdleCallback(run, { timeout: 2000 });
  }
  window.addEventListener("toolbox-ui-performance-sample", presented);
  return () => {
    window.removeEventListener("toolbox-ui-performance-sample", presented);
    if (idle !== undefined) window.cancelIdleCallback(idle);
    if (disposed) return;
    disposed = true;
    const key = ["port-processes"] as const;
    if (client.getQueryCache().find({ queryKey: key, exact: true })?.getObserversCount() === 0) {
      void client.cancelQueries({ queryKey: key, exact: true });
    }
  };
}
