import type { QueryClient } from "@tanstack/react-query";
import { commands, type PortProcessSnapshot, type PortProcessChanges } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";

export const portProcessQueryKey = ["port-processes"] as const;
export function applyProcessChanges(old: PortProcessSnapshot | undefined, update: PortProcessChanges) {
  const { snapshot, base, order, usage, iconKeys } = update;
  if (base === null) return snapshot;
  if (!old || old.revision !== base) return null;
  const rows = new Map(old.rows.map(row => [row.rowId, row]));
  const icons = new Map(old.applicationIcons.map(icon => [icon.key, icon]));
  for (const row of snapshot.rows) rows.set(row.rowId, row);
  for (const icon of snapshot.applicationIcons) icons.set(icon.key, icon);
  if (order.some(key => !rows.has(key)) || iconKeys.some(key => !icons.has(key))) return null;
  return { ...snapshot, rows: order.map(key => {
    const row = rows.get(key)!;
    return Object.hasOwn(usage, key) ? { ...row, usage: usage[key]! } : row;
  }), applicationIcons: iconKeys.map(key => icons.get(key)!) };
}

export function portProcessQueryOptions() {
  return {
    queryKey: portProcessQueryKey,
    queryFn: async ({ client }: { client: QueryClient }) => {
      const old = client.getQueryData<PortProcessSnapshot>(portProcessQueryKey);
      const update = await commandData(commands.portProcessChanges(old?.revision ?? null));
      return applyProcessChanges(old, update) ?? commandData(commands.listPortProcesses({ forceRefresh: false }));
    },
    // Match the native Windows snapshot interval; mounting must not immediately
    // repeat a just-completed, bounded startup or navigation-intent collection.
    staleTime: 2_000,
    gcTime: 60_000,
  };
}
export function preloadPortProcesses(client: QueryClient) {
  return client.prefetchQuery(portProcessQueryOptions());
}
