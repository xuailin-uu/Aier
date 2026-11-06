import type { QueryClient } from "@tanstack/react-query";
import { commands } from "../../lib/ipc/bindings";
import { networkCommandData } from "./ipc";

export function networkTrafficQueryOptions() {
  return {
    queryKey: ["network-snapshot"] as const,
    queryFn: () => networkCommandData(commands.getNetworkSnapshot()),
    staleTime: 1_000,
    gcTime: 60_000,
  };
}

export function networkSpeedSitesQueryOptions() {
  return {
    queryKey: ["network-speed-sites"] as const,
    queryFn: () => networkCommandData(commands.listNetworkSpeedSites()),
    staleTime: 1_000,
    gcTime: 60_000,
  };
}

// Reuse the page's two finite cache entries during navigation. These commands
// only read local state; HTTP probes remain owned by the visible page.
export function preloadNetworkMonitor(client: QueryClient) {
  return Promise.all([
    client.prefetchQuery({ ...networkTrafficQueryOptions(), retry: false }),
    client.prefetchQuery({ ...networkSpeedSitesQueryOptions(), retry: false }),
  ]);
}
