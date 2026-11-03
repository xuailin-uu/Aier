import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, type CloudListRequest, type CloudDocumentPage } from "../../lib/ipc/bindings";
import { listCloudDocuments } from "./list-request";

vi.mock("../../lib/ipc/bindings", () => ({ commands: { listCloudDocuments: vi.fn() } }));
const request: CloudListRequest = { allDocuments: false, kind: null, pinnedOnly: false, parentId: null, search: "", deleted: false, offset: 0, expandedIds: null, revealId: null, foldersOnly: false };
const page: CloudDocumentPage = { entries: [], nextOffset: null, offset: 0, ancestors: {}, activity: {}, paths: {}, foldersWithChildren: [] };
beforeEach(() => { vi.mocked(commands.listCloudDocuments).mockReset(); });

describe("bounded native catalog reader", () => {
  it("serializes the tree, pinned list and home table without busy retries", async () => {
    const releases: Array<() => void> = [];
    let active = 0, peak = 0;
    vi.mocked(commands.listCloudDocuments).mockImplementation(() => new Promise(resolve => {
      active++; peak = Math.max(peak, active);
      releases.push(() => { active--; resolve({ status: "ok", data: page }); });
    }));
    const calls = [listCloudDocuments(request), listCloudDocuments(request), listCloudDocuments(request)];
    for (let n = 0; n < 3; n++) {
      await vi.waitFor(() => expect(releases).toHaveLength(n + 1)); releases[n]?.();
    }
    await Promise.all(calls); expect(peak).toBe(1);
  });
  it("rejects overload at eight and skips canceled queued work", async () => {
    let finish!: () => void;
    vi.mocked(commands.listCloudDocuments).mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve({ status: "ok", data: page }); }));
    const first = listCloudDocuments(request);
    const cancellation = new AbortController();
    const canceled = Array.from({ length: 7 }, () => listCloudDocuments(request, cancellation.signal));
    const settled = Promise.allSettled(canceled);
    await expect(listCloudDocuments(request)).rejects.toThrow("8");
    cancellation.abort(); await vi.waitFor(() => expect(finish).toBeTypeOf("function")); finish();
    await first; expect((await settled).every(result => result.status === "rejected")).toBe(true);
    expect(commands.listCloudDocuments).toHaveBeenCalledOnce();
  });
  it("releases capacity after native failure and permits the next request", async () => {
    vi.mocked(commands.listCloudDocuments).mockRejectedValueOnce(new Error("fixture failure"));
    vi.mocked(commands.listCloudDocuments).mockResolvedValueOnce({ status: "ok", data: page });
    await expect(listCloudDocuments(request)).rejects.toThrow("fixture failure");
    await expect(listCloudDocuments(request)).resolves.toBe(page);
  });
});
