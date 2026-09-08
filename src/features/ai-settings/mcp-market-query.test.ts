import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import { createMarketRequests } from "./mcp-market-query";
import { marketQueryOptions, retainMarketQueries } from "./mcp-market-query";
import { QueryClient, QueryObserver, onlineManager } from "@tanstack/react-query";

vi.mock("../../lib/ipc/bindings", () => ({
  commands: { cancelMcpMarket: vi.fn() },
}));
const cancelled = vi.mocked(commands.cancelMcpMarket);
beforeEach(() => {
  cancelled.mockReset();
  cancelled.mockResolvedValue({ status: "ok", data: null });
});

describe("MCP market request ownership", () => {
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
