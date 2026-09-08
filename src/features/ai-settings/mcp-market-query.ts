import { commands } from "../../lib/ipc/bindings";
import type { QueryClient } from "@tanstack/react-query";
import { commandData, type CommandResult } from "./ipc";

// Mirrors the validated Rust market domain limit and the upstream pageSize contract.
export const marketPageSizeLimit = 40;

export const marketQueryOptions = {
  // IPC is local. WebView online status cannot determine Rust/proxy connectivity.
  networkMode: "always",
  retry: false,
  gcTime: 10 * 60_000,
  staleTime: 5 * 60_000,
  refetchOnWindowFocus: false,
  refetchOnReconnect: false,
  retryOnMount: false,
} as const;

export function retainMarketQueries(client: QueryClient): () => void {
  const cache = client.getQueryCache();
  const trim = () => {
    const completed = cache.findAll({ queryKey: ["mcp-market"] })
      // Newly built queries are idle BEFORE their observer attaches. Removing them here
      // detaches successful responses from the cache and starts an endless render/refetch loop.
      .filter((query) => query.getObserversCount() === 0 &&
        query.state.status !== "pending" && query.state.fetchStatus === "idle")
      .sort((a, b) => Math.max(b.state.dataUpdatedAt, b.state.errorUpdatedAt) -
        Math.max(a.state.dataUpdatedAt, a.state.errorUpdatedAt));
    for (const query of completed.slice(8)) cache.remove(query);
  };
  trim();
  return cache.subscribe((event) => {
    if (event.type === "updated" || event.type === "observerRemoved") trim();
  });
}

/** One page owns these requests; navigation/abort also waits for backend cleanup. */
export function createMarketRequests() {
  const active = new Map<string, Promise<void> | null>();

  const cancel = (owner: string): Promise<void> => {
    const existing = active.get(owner);
    if (existing) return existing;
    const pending = commandData(commands.cancelMcpMarket(owner)).then(
      () => undefined,
    );
    active.set(owner, pending);
    return pending;
  };

  return {
    async run<T>(
      signal: AbortSignal,
      action: (ownerId: string) => Promise<CommandResult<T>>,
    ): Promise<T> {
      if (signal.aborted) throw new DOMException("已取消", "AbortError");
      const owner = crypto.randomUUID();
      active.set(owner, null);
      const onAbort = () => {
        void cancel(owner).catch(() => undefined);
      };
      signal.addEventListener("abort", onAbort, { once: true });
      try {
        const result = await commandData(action(owner));
        if (signal.aborted) {
          await cancel(owner);
          throw new DOMException("已取消", "AbortError");
        }
        return result;
      } finally {
        signal.removeEventListener("abort", onAbort);
        const pending = active.get(owner);
        try {
          if (pending) await pending;
        } finally {
          active.delete(owner);
        }
      }
    },
    async cancelAll() {
      const results = await Promise.allSettled([...active.keys()].map(cancel));
      const failed = results.find((result) => result.status === "rejected");
      if (failed?.status === "rejected") throw failed.reason;
    },
  };
}
