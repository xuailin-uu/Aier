import { afterEach, expect, it, vi } from "vitest";
import type { TrayActivation } from "./ipc/bindings";
import { claimTrayNewChat, commitTrayRoute, listenTrayNavigation, nativeTrayDestination, navigateTrayRoute, observeTrayActivations, settleTrayRoute, trayDestination, trayNavigationKey } from "./tray-navigation";

afterEach(() => vi.unstubAllGlobals());

it("routes typed native actions through the same conversation and new-session paths", () => {
  expect(nativeTrayDestination({ kind: "settings" })).toBe("/settings");
  expect(nativeTrayDestination({ kind: "new" })).toBe("/ai/chat?trayNew=1");
  expect(nativeTrayDestination({ kind: "conversation", conversationId: "run:7" })).toBe("/ai/chat?notificationConversation=run%3A7");
});

it("accepts only tray targets and reuses the conversation link", () => {
  expect(trayDestination("settings")).toBe("/settings");
  expect(trayDestination("new")).toBe("/ai/chat?trayNew=1");
  expect(trayDestination("conversation:chat-1")).toBe("/ai/chat?notificationConversation=chat-1");
  for (const value of ["exit", "open", "conversation:", "conversation:a?x=y", "/settings", null]) {
    expect(trayDestination(value)).toBeNull();
  }
});

it("consumes the hibernated action once and stops listening after unmount", () => {
  const storage = new Map([[trayNavigationKey, "new"]]);
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key),
    removeItem: (key: string) => storage.delete(key),
  });
  vi.stubGlobal("window", new EventTarget());
  const navigate = vi.fn();
  const notify = () => window.dispatchEvent(Object.assign(new Event("storage"), { key: trayNavigationKey }));
  listenTrayNavigation(navigate)();
  const stop = listenTrayNavigation(navigate);
  notify();
  expect(navigate).toHaveBeenCalledExactlyOnceWith("/ai/chat?trayNew=1");
  storage.set(trayNavigationKey, "settings");
  notify();
  expect(navigate).toHaveBeenLastCalledWith("/settings");
  stop();
  storage.set(trayNavigationKey, "new");
  notify();
  expect(navigate).toHaveBeenCalledTimes(2);
});

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const intent = (id: string): TrayActivation => ({ id, destination: { kind: "new" }, retryRequired: false });

it("uses task notification targets without accepting a URL", () => {
  expect(nativeTrayDestination({
    kind: "completion", completion: { taskId: "read-only", target: { kind: "cloudDocuments" } },
  })).toBe("/files/drafts");
});

it("waits for restoration and prior consent, then acknowledges different targets in order", async () => {
  let ready = false;
  const next = vi.fn().mockResolvedValueOnce(intent("first")).mockResolvedValueOnce(intent("second")).mockResolvedValue(null);
  let resolve!: () => void;
  const decision = new Promise<void>(done => { resolve = done; });
  const handle = vi.fn(async (item: TrayActivation) => { if (item.id === "first") await decision; });
  const observer = observeTrayActivations({ next, ready: () => ready, handle, failed: vi.fn(), acknowledgement: { current: null } });
  observer.wake();
  observer.wake();
  observer.resume();
  expect(next).not.toHaveBeenCalled();
  ready = true;
  observer.resume();
  await flush();
  observer.wake();
  expect(handle).toHaveBeenCalledTimes(1);
  expect(next).toHaveBeenCalledExactlyOnceWith(null);
  resolve();
  await flush();
  expect(handle.mock.calls.map(([item]) => item.id)).toEqual(["first", "second"]);
  expect(next.mock.calls.map(([id]) => id)).toEqual([null, "first", "second"]);
  observer.dispose();
});

it("does not consume a stale or hidden read, or miss a wake during an empty read", async () => {
  let release!: (value: TrayActivation | null) => void;
  let ready = true;
  const next = vi.fn().mockImplementationOnce(() => new Promise(done => { release = done; }))
    .mockResolvedValueOnce(intent("me")).mockResolvedValueOnce(intent("me")).mockResolvedValue(null);
  const handle = vi.fn(async () => {});
  const observer = observeTrayActivations({ next, ready: () => ready, handle, failed: vi.fn(), acknowledgement: { current: null } });
  observer.wake();
  observer.wake();
  release(null);
  await Promise.resolve();
  ready = false;
  await flush();
  expect(handle).not.toHaveBeenCalled();
  ready = true;
  observer.resume();
  await flush();
  expect(handle).toHaveBeenCalledOnce();
  expect(next.mock.calls.map(([id]) => id)).toEqual([null, null, null, "me"]);
  observer.dispose();
  const waiting = observeTrayActivations({
    next: () => new Promise(done => { release = done; }), ready: () => ready, handle, failed: vi.fn(), acknowledgement: { current: null },
  });
  waiting.wake();
  waiting.dispose();
  release(intent("stale"));
  await flush();
  expect(handle).toHaveBeenCalledOnce();
});

it("retries an uncertain acknowledgement only when signalled and never repeats the new-chat action", async () => {
  const next = vi.fn().mockResolvedValueOnce(intent("one")).mockRejectedValueOnce(new Error("lost acknowledgement")).mockResolvedValue(null);
  const handle = vi.fn(async () => {});
  const failed = vi.fn();
  const observer = observeTrayActivations({ next, ready: () => true, handle, failed, acknowledgement: { current: null } });
  observer.wake();
  await flush();
  observer.resume();
  expect(next).toHaveBeenCalledTimes(2);
  expect(failed).toHaveBeenCalledOnce();
  observer.wake();
  await flush();
  expect(next.mock.calls.map(([id]) => id)).toEqual([null, "one", "one"]);
  expect(handle).toHaveBeenCalledOnce();
  observer.dispose();
});

it("only a matching chat route completion can start the next request", async () => {
  const finish = vi.fn();
  const state = { trayActivation: "chat" };
  const pending = navigateTrayRoute("chat", "/ai/chat?trayNew=1", () => {}).then(finish);
  commitTrayRoute("route-1", "/ai/chat?trayNew=1");
  expect(claimTrayNewChat({ trayActivation: "earlier" })).toBe(false);
  expect(claimTrayNewChat(state)).toBe(true);
  expect(claimTrayNewChat(state)).toBe(false);
  settleTrayRoute("stale");
  await flush();
  expect(finish).not.toHaveBeenCalled();
  settleTrayRoute("route-1");
  await pending;
  expect(finish).toHaveBeenCalledOnce();
  expect(claimTrayNewChat(state)).toBe(false);
  expect(claimTrayNewChat(null)).toBe(true);
  const settings = navigateTrayRoute("settings", "/settings", () => {});
  commitTrayRoute("route-2", "/settings");
  await settings;
  const superseded = navigateTrayRoute("chat-3", "/ai/chat?notificationConversation=a", () => {});
  commitTrayRoute("route-3", "/ai/chat?notificationConversation=a");
  commitTrayRoute("route-4", "/dashboard");
  await superseded;
});

it("acknowledges the action that just committed even when hidden, then pauses before starting the next", async () => {
  let ready = true;
  let finish!: (value: TrayActivation) => void;
  const release = vi.fn();
  const hold = vi.fn(() => release);
  const next = vi.fn().mockResolvedValueOnce(intent("one"))
    .mockImplementationOnce(() => new Promise(done => { finish = done; }))
    .mockResolvedValueOnce(intent("two")).mockResolvedValue(null);
  const handle = vi.fn(async (item: TrayActivation) => { if (item.id === "one") ready = false; });
  const observer = observeTrayActivations({ next, ready: () => ready, handle, hold, failed: vi.fn(), acknowledgement: { current: null } });
  observer.wake();
  await flush();
  expect(next.mock.calls.map(([id]) => id)).toEqual([null, "one"]);
  expect(hold).toHaveBeenCalledOnce();
  expect(release).not.toHaveBeenCalled();
  finish(intent("two"));
  await flush();
  expect(release).toHaveBeenCalledOnce();
  expect(handle).toHaveBeenCalledOnce();
  ready = true;
  observer.resume();
  await flush();
  expect(next.mock.calls.map(([id]) => id)).toEqual([null, "one", null, "two"]);
  expect(handle.mock.calls.map(([item]) => item.id)).toEqual(["one", "two"]);
  expect(release).toHaveBeenCalledTimes(2);
  observer.dispose();
});

it("retains a single receipt across a failed ACK, and releases it on recovery or teardown", async () => {
  for (const retry of [true, false]) {
    const release = vi.fn();
    const hold = vi.fn(() => release);
    const next = vi.fn().mockResolvedValueOnce(intent("one"))
      .mockRejectedValueOnce(new Error("uncertain")).mockResolvedValue(null);
    const handle = vi.fn(async () => {});
    const observer = observeTrayActivations({ next, ready: () => true, handle, hold, failed: vi.fn(), acknowledgement: { current: null } });
    observer.wake();
    await flush();
    expect(hold).toHaveBeenCalledOnce();
    expect(release).not.toHaveBeenCalled();
    if (retry) {
      observer.wake();
      await flush();
      expect(release).toHaveBeenCalledOnce();
    }
    expect(handle).toHaveBeenCalledOnce();
    observer.dispose();
    expect(release).toHaveBeenCalledOnce();
  }
});
