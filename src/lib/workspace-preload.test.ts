import { QueryClient } from "@tanstack/react-query";
import { createElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { preloadWorkspaceRoute, workspaceFeatureLoaders } from "./workspace-preload";

vi.mock("../components/shell/feature-theme-loader", () => ({ loadFeatureTheme: vi.fn(async () => ({})) }));

afterEach(() => vi.restoreAllMocks());

function blockedImport() {
  let reject!: (error: Error) => void;
  const promise = new Promise<never>((_, fail) => { reject = fail; });
  return { promise, reject };
}

describe("workspace navigation intent", () => {
  it("warms code for the requested feature without mounting the page", async () => {
    const page = vi.fn(() => createElement("div"));
    const preloadNetworkMonitor = vi.fn(async (_client: QueryClient): Promise<[void, void]> => [undefined, undefined]);
    const loader = vi.spyOn(workspaceFeatureLoaders, "/system/network").mockResolvedValue({ NetworkPage: page, preloadNetworkMonitor });
    const client = new QueryClient();
    await preloadWorkspaceRoute("/system/network", client);
    expect(loader).toHaveBeenCalledOnce();
    expect(preloadNetworkMonitor).toHaveBeenCalledExactlyOnceWith(client);
    expect(page).not.toHaveBeenCalled();
  });

  it("coalesces repeated intent and caps simultaneous preloads at two with no queue", async () => {
    const first = blockedImport(), second = blockedImport();
    const network = vi.spyOn(workspaceFeatureLoaders, "/system/network").mockReturnValue(first.promise);
    vi.spyOn(workspaceFeatureLoaders, "/system/ports").mockReturnValue(second.promise);
    const database = vi.spyOn(workspaceFeatureLoaders, "/database").mockRejectedValue(new Error("offline"));
    const client = new QueryClient();
    const pendingFirst = preloadWorkspaceRoute("/system/network", client);
    const pendingSecond = preloadWorkspaceRoute("/system/ports", client);
    await preloadWorkspaceRoute("/system/network", client);
    await preloadWorkspaceRoute("/database", client);
    expect(network).toHaveBeenCalledOnce();
    expect(database).not.toHaveBeenCalled();
    first.reject(new Error("offline")); second.reject(new Error("offline"));
    await Promise.all([pendingFirst, pendingSecond]);
    expect(database).not.toHaveBeenCalled();
    // Failure frees capacity, and the next intent may retry silently.
    await preloadWorkspaceRoute("/database", client);
    expect(database).toHaveBeenCalledOnce();
  });

  it("ignores unknown paths, including inherited object keys", async () => {
    const loader = vi.spyOn(workspaceFeatureLoaders, "/system/network");
    const client = new QueryClient();
    await preloadWorkspaceRoute("/unknown", client);
    await preloadWorkspaceRoute("toString", client);
    expect(loader).not.toHaveBeenCalled();
  });
});
