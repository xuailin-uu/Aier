import { beforeEach, expect, it, vi } from "vitest";
import type { CollectionHttpNotice } from "../../lib/ipc/bindings";

const mocks = vi.hoisted(() => ({ subscribe: vi.fn(), detach: vi.fn(), resume: vi.fn(), acknowledge: vi.fn(), disconnect: vi.fn(), channels: [] as Array<{ onmessage?: (notice: CollectionHttpNotice) => void }> }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, Channel: class { constructor() { mocks.channels.push(this); } onmessage?: (notice: CollectionHttpNotice) => void; } }));
vi.mock("../../lib/ipc/bindings", () => ({ commands: { subscribeApiCollectionRequests: mocks.subscribe, resumeCollectionObserver: mocks.resume, detachCollectionObserver: mocks.detach, acknowledgeApiCollectionRequests: mocks.acknowledge, disconnectApiCollectionRequests: mocks.disconnect } }));
beforeEach(() => { vi.resetModules(); vi.clearAllMocks(); mocks.channels.length = 0; mocks.acknowledge.mockResolvedValue({ status: "ok", data: null }); mocks.disconnect.mockResolvedValue({ status: "ok", data: null }); });

it("acknowledges early notices using their actual owner and serializes teardown before remount", async () => {
  const { connectCollectionHttp } = await import("./http-api");
  let release: (() => void) | undefined;
  mocks.subscribe.mockResolvedValueOnce({ status: "ok", data: "first" }).mockResolvedValueOnce({ status: "ok", data: "second" });
  const notice: CollectionHttpNotice = { sessionId: "first", sequence: 1, executions: [], websockets: [] };
  const onNotice = vi.fn(); const onError = vi.fn();
  const first = connectCollectionHttp(onNotice, onError);
  mocks.channels[0]?.onmessage?.(notice);
  await first.ready;
  expect(onNotice).toHaveBeenCalledWith(notice);
  expect(mocks.acknowledge).toHaveBeenCalledWith("first", 1);
  mocks.disconnect.mockImplementationOnce(() => new Promise(resolve => { release = () => resolve({ status: "ok", data: null }); }));
  const closing = first.close();
  const second = connectCollectionHttp(onNotice, onError);
  await vi.waitFor(() => expect(mocks.disconnect).toHaveBeenCalledTimes(1));
  expect(mocks.subscribe).toHaveBeenCalledTimes(1);
  mocks.channels[0]?.onmessage?.({ ...notice, sequence: 2 });
  expect(onNotice).toHaveBeenCalledTimes(1);
  release?.(); await closing; expect(await second.ready).toBe("second");
  await second.close(); expect(onError).not.toHaveBeenCalled();
});

it("allows another release attempt after the backend reports cleanup pending", async () => {
  const { connectCollectionHttp } = await import("./http-api");
  mocks.subscribe.mockResolvedValue({ status: "ok", data: "first" });
  const connection = connectCollectionHttp(vi.fn(), vi.fn()); await connection.ready;
  mocks.disconnect.mockResolvedValueOnce({ status: "error", error: { code: "collection.cleanup_pending", message: "still closing" } });
  await expect(connection.close()).rejects.toMatchObject({ code: "collection.cleanup_pending" });
  await connection.close(); expect(mocks.disconnect).toHaveBeenCalledTimes(2);
});


it("waits for in-flight starts before disconnecting and admits the next owner after cleanup", async () => {
  const { connectCollectionHttp } = await import("./http-api");
  mocks.subscribe.mockResolvedValueOnce({ status: "ok", data: "first" }).mockResolvedValueOnce({ status: "ok", data: "second" });
  const first = connectCollectionHttp(vi.fn(), vi.fn());
  await first.ready;
  let finishStart!: () => void;
  const barrier = new Promise<void>(resolve => { finishStart = resolve; });
  const closing = first.close(barrier);
  const second = connectCollectionHttp(vi.fn(), vi.fn());
  await Promise.resolve(); await Promise.resolve();
  expect(mocks.disconnect).not.toHaveBeenCalled();
  expect(mocks.subscribe).toHaveBeenCalledTimes(1);
  finishStart(); await closing;
  expect(mocks.disconnect).toHaveBeenCalledWith("first");
  expect(await second.ready).toBe("second");
  await second.close();
});

it("hands off one running collection without resending, ignoring stale delivery after reattach", async () => {
  const { connectCollectionHttp } = await import("./http-api");
  const ok = { status: "ok", data: null };
  const observe = vi.fn(), failed = vi.fn();
  const ownerId = crypto.randomUUID();
  mocks.subscribe.mockResolvedValueOnce({ status: "ok", data: ownerId });
  mocks.detach.mockResolvedValue(ok);
  mocks.resume.mockResolvedValue(ok);
  const first = connectCollectionHttp(observe, failed);
  expect(await first.ready).toBe(ownerId);
  const closed = first.close(undefined, true);
  expect(first.close(undefined, true)).toBe(closed);
  const next = connectCollectionHttp(observe, failed, {
    ownerId, observerId: ownerId, selected: "", nodes: [], search: "", socket: null, active: true,
  });
  expect(await next.ready).toBe(ownerId);
  const id = next.observer();
  expect(id).toBeTruthy();
  expect(id).not.toBe(ownerId);
  expect(mocks.subscribe).toHaveBeenCalledOnce();
  expect(mocks.detach).toHaveBeenCalledExactlyOnceWith(ownerId, ownerId);
  expect(mocks.resume).toHaveBeenCalledExactlyOnceWith(ownerId, ownerId, id, mocks.channels[1]);
  expect(mocks.disconnect).not.toHaveBeenCalled();
  const packet = { sequence: 8, executions: [], websockets: [] };
  for (const channel of mocks.channels) channel.onmessage?.({ ...packet, sessionId: ownerId });
  mocks.channels[1]?.onmessage?.({ ...packet, sessionId: id! });
  expect(observe).toHaveBeenCalledOnce();
  expect(mocks.acknowledge).toHaveBeenCalledExactlyOnceWith(id, 8);
  await next.close();
  expect(mocks.disconnect).toHaveBeenCalledExactlyOnceWith(id);
  expect(failed).not.toHaveBeenCalled();
});

it("does not silently start a new workspace when its previous receipt is stale", async () => {
  const { connectCollectionHttp } = await import("./http-api");
  const error = { code: "collection.channel_closed", message: "已失效" };
  mocks.resume.mockResolvedValueOnce({ status: "error", error });
  const failed = vi.fn();
  const connection = connectCollectionHttp(vi.fn(), failed, {
    ownerId: "owner", observerId: "old", selected: "", nodes: [], search: "", socket: null,
  });
  await expect(connection.ready).rejects.toMatchObject(error);
  await connection.close();
  expect(failed).toHaveBeenCalledWith(error);
  expect(mocks.subscribe).not.toHaveBeenCalled();
  expect(mocks.disconnect).not.toHaveBeenCalled();
});

it("joins discard, tab close and unmount behind the last request start", async () => {
  const { connectCollectionHttp } = await import("./http-api");
  const { closeCollectionObserver, ownCollectionObserver } = await import("./observer");
  mocks.subscribe.mockResolvedValueOnce({ status: "ok", data: "mounted" });
  const connection = connectCollectionHttp(vi.fn(), vi.fn());
  await connection.ready;
  let resolve!: () => void;
  const pending = new Promise<void>(done => { resolve = done; });
  const unbind = ownCollectionObserver("mounted", () => connection.close(pending));
  const discard = closeCollectionObserver("mounted");
  expect(closeCollectionObserver("mounted")).toBe(discard);
  unbind();
  const tabClose = closeCollectionObserver("mounted");
  await Promise.resolve();
  expect(mocks.disconnect).not.toHaveBeenCalled();
  resolve();
  await Promise.all([discard, tabClose, connection.close()]);
  await closeCollectionObserver("mounted");
  expect(mocks.disconnect).toHaveBeenCalledExactlyOnceWith("mounted");
});

it("retries unconfirmed release and never drops a replacement observer", async () => {
  const { closeCollectionObserver, ownCollectionObserver } = await import("./observer");
  const old = ownCollectionObserver("old", vi.fn());
  const current = vi.fn().mockResolvedValue(undefined);
  const unbind = ownCollectionObserver("current", current);
  old();
  mocks.disconnect.mockResolvedValueOnce({ status: "error", error: { code: "cleanup_pending" } });
  await expect(closeCollectionObserver("old")).rejects.toMatchObject({ code: "cleanup_pending" });
  await closeCollectionObserver("old");
  expect(mocks.disconnect.mock.calls).toEqual([["old"], ["old"]]);
  expect(current).not.toHaveBeenCalled();
  await closeCollectionObserver("current");
  expect(current).toHaveBeenCalledOnce();
  unbind();
});

it("serializes detached release with a fresh subscribe, also on failure", async () => {
  const { closeCollectionObserver } = await import("./observer");
  const { connectCollectionHttp } = await import("./http-api");
  let fail!: () => void;
  mocks.disconnect.mockImplementationOnce(() => new Promise((_, reject) => {
    fail = () => reject(new Error("missing release acknowledgement"));
  }));
  mocks.subscribe.mockResolvedValueOnce({ status: "ok", data: "new" });
  const old = closeCollectionObserver("detached");
  const fresh = connectCollectionHttp(vi.fn(), vi.fn());
  await vi.waitFor(() => expect(mocks.disconnect).toHaveBeenCalledOnce());
  expect(mocks.subscribe).not.toHaveBeenCalled();
  fail();
  await expect(old).rejects.toThrow("missing release acknowledgement");
  expect(await fresh.ready).toBe("new");
  await fresh.close();
  expect(mocks.disconnect.mock.calls).toEqual([["detached"], ["new"]]);
});
