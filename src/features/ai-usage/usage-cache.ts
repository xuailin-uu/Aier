import type { QueryClient } from "@tanstack/react-query";
import type { AiUsageRange } from "../../lib/ipc/bindings";

const analytics = ["ai-usage-analytics"] as const;
const logs = ["ai-usage-logs"] as const;

// The host resolves "today" against local midnight. A fresh result from
// yesterday must not be the first frame of today's report.
export function usageKey<T extends { range: AiUsageRange }>(kind: "analytics" | "logs", query: T) {
  const prefix = kind === "analytics" ? analytics : logs;
  return [...prefix, query, query.range === "today" ? new Date().toDateString() : null] as const;
}

export function invalidateUsage(client: QueryClient) {
  void client.invalidateQueries({ queryKey: analytics });
  void client.invalidateQueries({ queryKey: logs });
}
