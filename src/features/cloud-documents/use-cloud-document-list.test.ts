import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { InfiniteQueryObserver, QueryClient } from "@tanstack/react-query";
import { commands, type CloudDocumentMeta, type CloudDocumentPage, type CloudListRequest } from "../../lib/ipc/bindings";
import { CLOUD_LIST_MAX_PAGES, cloudListQueryOptions, mergeCloudDocumentPages } from "./use-cloud-document-list";

vi.mock("../../lib/ipc/bindings", () => ({ commands: { listCloudDocuments: vi.fn() } }));
const request: Omit<CloudListRequest, "offset"> = { allDocuments: false, kind: null, pinnedOnly: false, parentId: null, search: "", deleted: false, expandedIds: [], revealId: null, foldersOnly: false };
const page = (offset: number, nextOffset: number | null, entries: CloudDocumentMeta[] = []): CloudDocumentPage => ({ entries, offset, nextOffset, ancestors: {}, activity: {}, paths: {}, foldersWithChildren: [] });
const meta = (id: string, name = id): CloudDocumentMeta => ({ id, name, kind: "text", parentId: null, schemaVersion: 1, revision: "r1", baseRevision: null, contentHash: "hash", contentBytes: 0, encoding: "utf8", copiedFrom: null, lastOperation: null, createdAt: "2026-11-04", updatedAt: "2026-11-04", deleted: false, pinned: false, folderColor: null });
const cleanups: Array<() => void> = [];
beforeEach(() => { vi.mocked(commands.listCloudDocuments).mockReset(); });
afterEach(() => { for (const cleanup of cleanups.splice(0)) cleanup(); });
function observer(nextRequest = request) {
  const client = new QueryClient();
  const query = new InfiniteQueryObserver(client, cloudListQueryOptions("cloud-documents", nextRequest, { enabled: false }));
  const unsubscribe = query.subscribe(() => {});
  cleanups.push(() => { unsubscribe(); client.clear(); });
  return query;
}

describe("cloud document scroll loading", () => {
  it("loads only the first batch initially and follows the native continuation", async () => {
    vi.mocked(commands.listCloudDocuments).mockImplementation(async request => ({ status: "ok", data: page(request.offset, request.offset === 0 ? 100 : null) }));
    const query = observer();
    await query.refetch();
    expect(commands.listCloudDocuments).toHaveBeenCalledTimes(1);
    expect(query.getCurrentResult().hasNextPage).toBe(true);
    await query.fetchNextPage();
    expect(vi.mocked(commands.listCloudDocuments).mock.calls.map(([request]) => request.offset)).toEqual([0, 100]);
    expect(query.getCurrentResult().hasNextPage).toBe(false);
  });
  it("does not repeat revealId when scrolling forward or backward from a located batch", async () => {
    vi.mocked(commands.listCloudDocuments).mockImplementation(async request => ({ status: "ok", data: page(request.revealId ? 100 : request.offset, request.offset === 200 ? null : (request.revealId ? 200 : request.offset + 100)) }));
    const query = observer({ ...request, revealId: "located" });
    await query.refetch(); await query.fetchNextPage(); await query.fetchPreviousPage();
    expect(vi.mocked(commands.listCloudDocuments).mock.calls.map(([request]) => [request.offset, request.revealId])).toEqual([[0, "located"], [200, null], [0, null]]);
    expect(query.getCurrentResult().data?.pages.map(value => value.offset)).toEqual([0, 100, 200]);
  });
  it("retains existing batches after continuation failure and permits explicit retry", async () => {
    vi.mocked(commands.listCloudDocuments).mockResolvedValueOnce({ status: "ok", data: page(0, 100, [meta("first")]) }).mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({ status: "ok", data: page(100, null, [meta("second")]) });
    const query = observer(); await query.refetch(); await query.fetchNextPage();
    expect(query.getCurrentResult().isFetchNextPageError).toBe(true);
    expect(mergeCloudDocumentPages(query.getCurrentResult().data!.pages)?.entries.map(value => value.id)).toEqual(["first"]);
    await query.fetchNextPage();
    expect(query.getCurrentResult().isError).toBe(false);
    expect(mergeCloudDocumentPages(query.getCurrentResult().data!.pages)?.entries.map(value => value.id)).toEqual(["first", "second"]);
  });
  it("caps retained batches even if a malformed catalog continues beyond its native entity budget", async () => {
    vi.mocked(commands.listCloudDocuments).mockImplementation(async request => ({ status: "ok", data: page(request.offset, request.offset + 100) }));
    const query = observer(); await query.refetch();
    for (let index = 0; index < CLOUD_LIST_MAX_PAGES; index++) await query.fetchNextPage();
    expect(query.getCurrentResult().data?.pages).toHaveLength(CLOUD_LIST_MAX_PAGES);
  });
  it("includes filters and catalog version in the scope so old rows cannot satisfy a new list", () => {
    const first = cloudListQueryOptions("cloud-documents-home", request);
    expect(cloudListQueryOptions("cloud-documents-home", { ...request, search: "new", deleted: true }, { version: 1 }).queryKey).not.toEqual(first.queryKey);
  });
});

describe("merged catalog metadata", () => {
  it("keeps order and metadata while eliminating duplicate row identities across refreshed batches", () => {
    const first = { ...page(0, 100, [meta("one"), meta("two")]), paths: { one: "folder / one" }, ancestors: { one: ["folder"] } };
    const last = page(100, null, [meta("two", "renamed"), meta("three")]);
    const data = mergeCloudDocumentPages([first, last])!;
    expect(data.entries.map(value => value.name)).toEqual(["one", "renamed", "three"]);
    expect(data.paths.one).toBe("folder / one"); expect(data.ancestors.one).toEqual(["folder"]); expect(data.nextOffset).toBeNull();
  });
  it("does not accumulate unrelated metadata from native responses", () => {
    const data = mergeCloudDocumentPages([{ ...page(0, null, [meta("kept")]), paths: { discarded: "other" }, ancestors: { discarded: ["other"] }, activity: { discarded: { lastAccessedAt: null, syncedRevision: null } }, foldersWithChildren: ["discarded"] }])!;
    expect(Object.keys(data.paths)).toEqual(["kept"]); expect(Object.keys(data.ancestors)).toEqual(["kept"]); expect(data.activity).toEqual({}); expect(data.foldersWithChildren).toEqual([]);
    expect(mergeCloudDocumentPages([])).toBeUndefined();
  });
});
