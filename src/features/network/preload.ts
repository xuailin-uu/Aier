import { useLayoutEffect } from "react";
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
type Clock = {
  consumers: Map<symbol, TrafficInterval>;
  schedule: () => void;
};
const clocks = new WeakMap<QueryClient, Clock>();

function createTrafficClock(client: QueryClient): Clock {
  const consumers = new Map<symbol, TrafficInterval>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let delay: number | undefined;
  function schedule() {
    const next = consumers.size && !document.hidden ? Math.min(...consumers.values()) : undefined;
    // Mounting or releasing a slower pane must not postpone the next sample.
    if (delay === next && timer !== undefined) return;
    clearTimeout(timer);
    timer = undefined;
    delay = next;
    if (next === undefined) return;
    timer = setTimeout(() => {
      timer = undefined;
      if (!document.hidden && consumers.size) {
        void client.prefetchQuery({ ...networkTrafficQueryOptions(), staleTime: 900, retry: false });
      }
      schedule();
    }, next);
  }
  document.addEventListener("visibilitychange", schedule);
  return { consumers, schedule };
}

export function subscribeTraffic(client: QueryClient, interval: TrafficInterval) {
  const clock = clocks.get(client) ?? createTrafficClock(client);
  clocks.set(client, clock);
  const owner = Symbol();
  clock.consumers.set(owner, interval);
  clock.schedule();
  return () => {
    if (!clock.consumers.delete(owner)) return;
    clock.schedule();
    if (!clock.consumers.size) {
      document.removeEventListener("visibilitychange", clock.schedule);
      clocks.delete(client);
    }
  };
}

export function useNetworkTraffic(enabled: boolean, interval: TrafficInterval | false) {
  const client = useQueryClient();
  useLayoutEffect(() => enabled && interval !== false ? subscribeTraffic(client, interval) : undefined, [client, enabled, interval]);
  return useQuery({ ...networkTrafficQueryOptions(), enabled, subscribed: enabled, retry: false });
}
