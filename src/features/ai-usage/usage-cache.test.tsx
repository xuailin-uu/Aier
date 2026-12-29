import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "react";
import { expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { commands, type AiUsageRange } from "../../lib/ipc/bindings";
import { invalidateUsage, usageKey } from "./usage-cache";
import { useAiUsageAnalytics, useAiUsageLogs } from "./analytics-data";

vi.mock("../../lib/ipc/bindings", () => ({ commands: {
  getAiUsageAnalytics: vi.fn(async () => ({ status: "ok", data: { range: "days7" } })),
  listAiUsageLogs: vi.fn(async ({ pageSize }) => ({ status: "ok", data: { items: [], pageSize } })),
} }));

it("概览和使用分析共享统计，返回同一页首帧就有日志，过期只在后台更新", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("isTauri", true);
  const { root } = createCommitHost();
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: 10_000, retry: false } } });
  const frames: [AiUsageRange | undefined, number | undefined, boolean][] = [];
  function Page({ size }: { size: number }) {
    const filter = { range: "days7", model: null, projectGroupId: null, outcome: null } as const;
    const stats = useAiUsageAnalytics(filter);
    const logs = useAiUsageLogs({ ...filter, search: null, statusClass: null, page: 1,
      pageSize: size, sortBy: "createdAt", sortDir: "desc" });
    frames.push([stats.data?.range, logs.data?.pageSize, stats.isFetching]);
    return null;
  }
  async function switchTo(size: number) {
    await act(() => root.render(null));
    await act(async () => vi.advanceTimersByTimeAsync(10));
    frames.length = 0;
    await act(async () => root.render(<QueryClientProvider client={client}><Page size={size} /></QueryClientProvider>));
    return frames[0];
  }
  try {
    await switchTo(6);
    await switchTo(20);
    const first = await switchTo(6);
    expect([commands.getAiUsageAnalytics, commands.listAiUsageLogs].map(fn => vi.mocked(fn).mock.calls.length)).toEqual([1, 2]);
    expect(first).toEqual(["days7", 6, false]);
    await act(async () => vi.advanceTimersByTimeAsync(10_001));
    expect(await switchTo(20)).toEqual(["days7", 20, true]);
    expect(commands.getAiUsageAnalytics).toHaveBeenCalledTimes(2);
    expect(commands.listAiUsageLogs).toHaveBeenCalledTimes(3);
    await act(() => root.render(null));
    invalidateUsage(client);
    expect(await switchTo(6)).toEqual(["days7", 6, true]);
    expect(commands.getAiUsageAnalytics).toHaveBeenCalledTimes(3);
    expect(commands.listAiUsageLogs).toHaveBeenCalledTimes(4);
    await act(() => root.render(null));
    await act(async () => vi.advanceTimersByTimeAsync(60_001));
    expect(client.getQueryCache().getAll()).toHaveLength(0);
  } finally {
    await act(() => root.unmount());
    client.clear();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});

it("今日统计和日志按本地午夜分开，跨日不显示昨日缓存", () => {
  vi.useFakeTimers();
  try {
    const filter = { range: "today" } as const;
    vi.setSystemTime(new Date(2026, 11, 26, 23, 59, 59));
    const stats = usageKey("analytics", filter);
    const logs = usageKey("logs", filter);
    vi.setSystemTime(new Date(2026, 11, 27));
    expect(usageKey("analytics", filter)).not.toEqual(stats);
    expect(usageKey("logs", filter)).not.toEqual(logs);
  } finally { vi.useRealTimers(); }
});
