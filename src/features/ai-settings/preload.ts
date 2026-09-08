// Lightweight public entry point for the app shell: never import market UI or icon bundles here.
import { isTauri } from "@tauri-apps/api/core";
import { commands } from "../../lib/ipc/bindings";
import { createMarketRequests } from "./mcp-market-requests";

export function createMcpMarketPreauthentication() {
  const requests = createMarketRequests();
  let active: { controller: AbortController; task: Promise<void> } | null = null;

  return {
    start(): Promise<void> {
      if (!isTauri()) return Promise.resolve();
      if (active) return active.task;
      const controller = new AbortController();
      const task = requests.run(controller.signal, (ownerId) => commands.authenticateMcpMarket(ownerId))
        // Best-effort warming must never block navigation or show an error for an unopened market.
        .then(() => undefined, () => undefined)
        .finally(() => { if (active?.controller === controller) active = null; });
      active = { controller, task };
      return task;
    },
    async cancel(): Promise<void> {
      const pending = active;
      if (!pending) return;
      pending.controller.abort();
      await pending.task;
    },
  };
}
