import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { commands, type DirectoryEntry, type DirectoryPage } from "../../lib/ipc/bindings";
import { continueDirectory, directoryListing, shouldContinue } from "./locations";

afterEach(() => { vi.restoreAllMocks(); });

it("starts at 80% of each batch and uses the actual search page size", () => {
  for (const limit of [500, 256]) {
    for (const loaded of [limit, limit * 2, limit * 10]) {
      const start = loaded - Math.floor(limit / 5);
      expect(shouldContinue(start - 1, loaded, limit)).toBe(false);
      expect(shouldContinue(start, loaded, limit)).toBe(true);
    }
  }
  expect(shouldContinue(0, 0)).toBe(false);
});

it("merges a cursor once and ignores a response after a refresh", async () => {
  const client = new QueryClient();
  const options = directoryListing("folder");
  const entry = { name: "sample" } as DirectoryEntry;
  const page: DirectoryPage = { entries: Array(500).fill(entry), parent: null, nextCursor: "a", total: 1100 };
  client.setQueryData(options.queryKey, page);
  const observer = new QueryObserver(client, { ...options, staleTime: Infinity });
  const release = observer.subscribe(() => {});
  const ipc = vi.spyOn(commands, "listDirectoryPage").mockResolvedValue({ status: "ok", data: { ...page, nextCursor: "b" } });
  const load = (index: number) => continueDirectory(client, "folder", "nameAsc", false, false, index);
  load(399);
  expect(ipc).not.toHaveBeenCalled();
  load(400); load(480);
  expect(ipc).toHaveBeenCalledTimes(1);
  await vi.waitFor(() => expect(client.getQueryData(options.queryKey)?.entries).toHaveLength(1000));
  load(900);
  client.setQueryData(options.queryKey, { ...page, nextCursor: "fresh" });
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(ipc).toHaveBeenCalledTimes(2);
  expect(client.getQueryData(options.queryKey)?.nextCursor).toBe("fresh");
  release(); client.clear();
});
