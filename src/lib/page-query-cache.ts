import type { QueryClient, QueryKey } from "@tanstack/react-query";

// Before requesting another page, keep at most two completed, unused
// results for this list (one per workspace pane). Never detach a pending
// query between its render and subscription, or cancel an in-flight read.
export function trimPageResults(client: QueryClient, family: QueryKey) {
  const cache = client.getQueryCache();
  const inactive = cache.findAll({ queryKey: family, fetchStatus: "idle" })
    .filter(query => query.getObserversCount() === 0 && query.state.status !== "pending")
    .sort((a, b) => Math.max(b.state.dataUpdatedAt, b.state.errorUpdatedAt)
      - Math.max(a.state.dataUpdatedAt, a.state.errorUpdatedAt));
  for (const query of inactive.slice(2)) cache.remove(query);
}
