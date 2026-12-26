import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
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

type TrafficInterval = 1000 | 2000 | 5000 | 10000 | 30000 | 60000;
type Clock = { consumers: Map<symbol, number>; timer?: ReturnType<typeof setTimeout> };
const clocks = new WeakMap<QueryClient, Clock>();

export function subscribeTraffic(client: QueryClient, interval: TrafficInterval) {
  const clock: Clock = clocks.get(client) ?? { consumers: new Map() };
  clocks.set(client, clock);
  const owner = Symbol();
  clock.consumers.set(owner, interval);
  function schedule() {
    clearTimeout(clock.timer);
    if (!clock.consumers.size || document.hidden) return;
    clock.timer = setTimeout(() => {
      if (document.hidden) return;
      void client.prefetchQuery({ ...networkTrafficQueryOptions(), staleTime: 900, retry: false });
      schedule();
    }, Math.min(...clock.consumers.values()));
  }
  document.addEventListener("visibilitychange", schedule);
  schedule();
  return () => {
    document.removeEventListener("visibilitychange", schedule);
    clock.consumers.delete(owner);
    schedule();
  };
}
export function useNetworkTraffic(enabled: boolean, interval: TrafficInterval | false) {
  const client = useQueryClient();
  useEffect(() => enabled && interval !== false ? subscribeTraffic(client, interval) : undefined, [client, enabled, interval]);
  return useQuery({ ...networkTrafficQueryOptions(), enabled, retry: false });
}
