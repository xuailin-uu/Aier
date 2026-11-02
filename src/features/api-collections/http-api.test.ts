import { beforeEach, expect, it, vi } from "vitest";
import type { CollectionHttpNotice } from "../../lib/ipc/bindings";

const mocks = vi.hoisted(() => ({ subscribe: vi.fn(), acknowledge: vi.fn(), disconnect: vi.fn(), channels: [] as Array<{ onmessage?: (notice: CollectionHttpNotice) => void }> }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, Channel: class { constructor() { mocks.channels.push(this); } onmessage?: (notice: CollectionHttpNotice) => void; } }));
vi.mock("../../lib/ipc/bindings", () => ({ commands: { subscribeApiCollectionRequests: mocks.subscribe, acknowledgeApiCollectionRequests: mocks.acknowledge, disconnectApiCollectionRequests: mocks.disconnect } }));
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
