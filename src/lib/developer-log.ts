import type { QueryClient } from "@tanstack/react-query";
import { commands, type DeveloperLogPage, type DiagnosticEntry } from "./ipc/bindings";

export const developerLogKey = ["developer-logs"] as const;

export async function resolveDeveloperStack(client: QueryClient, entry: DiagnosticEntry) {
  if (entry.stackState !== "pending" && entry.stackState !== "resolving") return;
  const resolved = await client.fetchQuery({
    queryKey: ["developer-stack", entry.id, entry.time],
    queryFn: async () => {
      const result = await commands.developerLogResolveStack(entry.id);
      if (result.status === "error") throw result.error;
      return result.data;
    },
    retry: false,
    gcTime: 0,
  });
  if (resolved.id !== entry.id || resolved.time !== entry.time) {
    throw new Error("错误栈回执已过期，请刷新后查看。");
  }
  // Update existing rows only. A completed read cannot bring back a discarded
  // page, change the cursor, or replace an event that rolled off during export.
  client.setQueriesData<DeveloperLogPage>({ queryKey: developerLogKey }, (page) => {
    if (!page) return page;
    const index = page.entries.findIndex(item => item.id === entry.id && item.time === entry.time);
    if (index < 0) return page;
    const entries = page.entries.slice();
    entries[index] = resolved;
    return { ...page, entries };
  });
}
