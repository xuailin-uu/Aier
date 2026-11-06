import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { commands } from "../../lib/ipc/bindings";
import { networkSpeedSitesQueryOptions, networkTrafficQueryOptions, preloadNetworkMonitor } from "./preload";

vi.mock("../../lib/ipc/bindings", () => ({ commands: {
  getNetworkSnapshot: vi.fn(),
  listNetworkSpeedSites: vi.fn(),
  runNetworkSpeedTests: vi.fn(),
} }));

const clients: QueryClient[] = [];
afterEach(() => {
  clients.splice(0).forEach(client => client.clear());
  vi.resetAllMocks();
});
function client() {
  const value = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  clients.push(value);
  return value;
}

describe("network navigation prefetch", () => {
  it("coalesces local reads and reuses fresh data on mount without starting HTTP probes", async () => {
    const snapshot = { sampledAt: "2026-11-06T00:00:00Z", uploadBytesPerSecond: 0,
      downloadBytesPerSecond: 0, activeConnections: 0, uploadedBytes: 0, downloadedBytes: 0, adapters: [] };
    vi.mocked(commands.getNetworkSnapshot).mockResolvedValue({ status: "ok", data: snapshot });
    vi.mocked(commands.listNetworkSpeedSites).mockResolvedValue({ status: "ok", data: [] });
    const cache = client();
    await Promise.all([preloadNetworkMonitor(cache), preloadNetworkMonitor(cache)]);
    expect(await cache.fetchQuery(networkTrafficQueryOptions())).toEqual(snapshot);
    expect(await cache.fetchQuery(networkSpeedSitesQueryOptions())).toEqual([]);
    expect(commands.getNetworkSnapshot).toHaveBeenCalledOnce();
    expect(commands.listNetworkSpeedSites).toHaveBeenCalledOnce();
    expect(commands.runNetworkSpeedTests).not.toHaveBeenCalled();
  });

  it("keeps failed reads as errors without retrying or inventing an empty snapshot", async () => {
    vi.mocked(commands.getNetworkSnapshot).mockRejectedValue(new Error("snapshot unavailable"));
    vi.mocked(commands.listNetworkSpeedSites).mockResolvedValue({ status: "ok", data: [] });
    const cache = client();
    await preloadNetworkMonitor(cache);
    expect(commands.getNetworkSnapshot).toHaveBeenCalledOnce();
    expect(cache.getQueryState(networkTrafficQueryOptions().queryKey)?.status).toBe("error");
    expect(cache.getQueryData(networkTrafficQueryOptions().queryKey)).toBeUndefined();
    expect(commands.runNetworkSpeedTests).not.toHaveBeenCalled();
  });
});
