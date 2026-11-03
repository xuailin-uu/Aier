import type { QueryClient } from "@tanstack/react-query";
import { commands } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";

export const portProcessQueryKey = ["port-processes"] as const;
export function portProcessQueryOptions() {
  return {
    queryKey: portProcessQueryKey,
    queryFn: () => commandData(commands.listPortProcesses({ forceRefresh: false })),
    // Match the native Windows snapshot interval; mounting must not immediately
    // repeat a just-completed, bounded startup or navigation-intent collection.
    staleTime: 2_000,
    gcTime: 60_000,
  };
}
export function preloadPortProcesses(client: QueryClient) {
  return client.prefetchQuery(portProcessQueryOptions());
}
