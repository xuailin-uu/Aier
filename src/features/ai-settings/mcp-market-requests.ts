import { commands } from "../../lib/ipc/bindings";
import { commandData, type CommandResult } from "./ipc";

/** One view or app-shell preloader owns these requests and waits for cancellation cleanup. */
export function createMarketRequests() {
  const active = new Map<string, Promise<void> | null>();

  const cancel = (owner: string): Promise<void> => {
    const existing = active.get(owner);
    if (existing) return existing;
    const pending = commandData(commands.cancelMcpMarket(owner)).then(() => undefined);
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
      const onAbort = () => { void cancel(owner).catch(() => undefined); };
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

export type MarketRequests = ReturnType<typeof createMarketRequests>;
