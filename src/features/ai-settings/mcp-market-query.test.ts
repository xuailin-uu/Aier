import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import { createMarketRequests, loadMappedMarketPage, loadMarketCategoryCounts } from "./mcp-market-query";
import { marketQueryOptions, retainMarketQueries } from "./mcp-market-query";
import { QueryClient, QueryObserver, onlineManager } from "@tanstack/react-query";

vi.mock("../../lib/ipc/bindings", () => ({
  commands: { cancelMcpMarket: vi.fn(), getMcpMarketCategoryCounts: vi.fn(),
    searchMcpMarket: vi.fn(), viewMcpMarketService: vi.fn() },
}));
const cancelled = vi.mocked(commands.cancelMcpMarket);
beforeEach(() => {
  cancelled.mockReset();
  cancelled.mockResolvedValue({ status: "ok", data: null });
  vi.mocked(commands.getMcpMarketCategoryCounts).mockReset();
  vi.mocked(commands.searchMcpMarket).mockReset();
  vi.mocked(commands.viewMcpMarketService).mockReset();
});

describe("MCP market request ownership", () => {
  it("loads a default market page with one list request and no per-item detail lookups", async () => {
    const page = { items: [], categories: ["developer"], currentPage: 1, pageSize: 20,
      totalCount: 0, totalPages: 0 };
    vi.mocked(commands.searchMcpMarket).mockResolvedValue({ status: "ok", data: page });
    await expect(loadMappedMarketPage(createMarketRequests(), new AbortController().signal, {
      category: "all", q: "", page: 1, pageSize: 20, rawCategories: ["developer"], sort: "installCount",
    })).resolves.toEqual(page);
    expect(commands.searchMcpMarket).toHaveBeenCalledOnce();
    expect(commands.viewMcpMarketService).not.toHaveBeenCalled();
  });

  it("loads approximate persisted counts with one typed command even when totals change", async () => {
    const cached = { sourceTotalCount: 10, counts: [{ category: "developer", count: 8 }] };
    const load = vi.mocked(commands.getMcpMarketCategoryCounts);
    load.mockResolvedValue({ status: "ok", data: cached });
    await expect(loadMarketCategoryCounts(createMarketRequests(), new AbortController().signal,
      ["developer", "developer", "", "weather"], 20)).resolves.toEqual(cached);
    expect(load).toHaveBeenCalledOnce();
    expect(load).toHaveBeenCalledWith({ ownerId: expect.any(String), sourceTotalCount: 20,
      categories: ["developer", "weather"] });
  });

  it("does not read or fill category caches after cancellation", async () => {
    const abort = new AbortController();
    abort.abort();
    await expect(loadMarketCategoryCounts(createMarketRequests(), abort.signal,
      ["developer"], 20)).rejects.toMatchObject({ name: "AbortError" });
    expect(commands.getMcpMarketCategoryCounts).not.toHaveBeenCalled();
  });

  it("retains a newly created search while eight older pages are cached", async () => {
    const client = new QueryClient();
    for (let page = 1; page <= 8; page++) {
      client.setQueryData(["mcp-market", "page", page], `page-${page}`);
    }
    const unsubscribe = retainMarketQueries(client);
    const key = ["mcp-market", "search", "github"];
    const observer = new QueryObserver(client, { ...marketQueryOptions, queryKey: key, queryFn: async () => "github result" });
    const detach = observer.subscribe(() => undefined);
    try {
      await observer.refetch();
      expect(client.getQueryData(key)).toBe("github result");
    } finally {
      unsubscribe();
      detach();
      client.clear();
    }
  });
  it("bounds completed cache entries without evicting pending prefetches", async () => {
    const client = new QueryClient();
    const unsubscribe = retainMarketQueries(client);
    let release!: (value: string) => void;
    const pending = client.prefetchQuery({
      ...marketQueryOptions,
      queryKey: ["mcp-market", "prefetch"],
      queryFn: () => new Promise<string>((resolve) => { release = resolve; }),
    });
    try {
      for (let page = 1; page <= 30; page++) client.setQueryData(["mcp-market", "page", page], page);
      expect(client.getQueryCache().findAll({ queryKey: ["mcp-market", "page"] })).toHaveLength(8);
      expect(client.getQueryState(["mcp-market", "prefetch"])?.fetchStatus).toBe("fetching");
      release("prefetched page");
      await pending;
      expect(client.getQueryData(["mcp-market", "prefetch"])).toBe("prefetched page");
      expect(client.getQueryCache().findAll({ queryKey: ["mcp-market"] })).toHaveLength(8);
    } finally {
      unsubscribe();
      client.clear();
    }
  });
  it("dispatches local IPC even when WebView reports offline", async () => {
    const client = new QueryClient();
    const previous = onlineManager.isOnline();
    onlineManager.setOnline(false);
    try {
      const action = vi.fn(async () => "market result");
      const pending = client.fetchQuery({
        ...marketQueryOptions,
        queryKey: ["mcp-market", "offline-regression"],
        queryFn: action,
      });
      expect(action).toHaveBeenCalledOnce();
      await expect(pending).resolves.toBe("market result");
    } finally {
      client.clear();
      onlineManager.setOnline(previous);
    }
  });
  it("does not start already aborted queries", async () => {
    const abort = new AbortController();
    abort.abort();
    const action = vi.fn();
    await expect(
      createMarketRequests().run(abort.signal, action),
    ).rejects.toMatchObject({ name: "AbortError" });
    expect(action).not.toHaveBeenCalled();
  });

  it("aborting an active query cancels exactly its owner and removes completed ownership", async () => {
    const requests = createMarketRequests();
    const abort = new AbortController();
    let finish!: (result: { status: "ok"; data: string }) => void;
    const action = vi.fn(
      (_ownerId: string) =>
        new Promise<{ status: "ok"; data: string }>((resolve) => {
          finish = resolve;
        }),
    );
    const pending = requests.run(abort.signal, action);
    abort.abort();
    finish({ status: "ok", data: "late result" });
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
    expect(cancelled).toHaveBeenCalledTimes(1);
    expect(cancelled).toHaveBeenCalledWith(action.mock.calls[0]?.[0]);
    await requests.cancelAll();
    expect(cancelled).toHaveBeenCalledTimes(1);
  });

  it("waits for cancellation acknowledgement before completing cleanup", async () => {
    let release!: (result: { status: "ok"; data: null }) => void;
    cancelled.mockReturnValue(
      new Promise((resolve) => {
        release = resolve;
      }),
    );
    const requests = createMarketRequests();
    const abort = new AbortController();
    let finish!: (result: { status: "ok"; data: number }) => void;
    const pending = requests.run(
      abort.signal,
      () =>
        new Promise<{ status: "ok"; data: number }>((resolve) => {
          finish = resolve;
        }),
    );
    abort.abort();
    finish({ status: "ok", data: 1 });
    let ended = false;
    const observed = pending.catch(() => {
      ended = true;
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(ended).toBe(false);
    release({ status: "ok", data: null });
    await observed;
    expect(ended).toBe(true);
  });
});
