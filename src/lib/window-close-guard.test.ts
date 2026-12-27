import { describe, expect, it, vi } from "vitest";
import { createWindowCloseGuardLifecycle, getWindowOwnerId, subscribeWindowOwner } from "./window-close-guard";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((finish) => { resolve = finish; });
  return { promise, resolve };
}

function fixture() {
  const callbacks: Array<() => Promise<void>> = [];
  const unlisten = vi.fn();
  const dependencies = {
    listen: vi.fn(async (close: () => Promise<void>): Promise<() => void> => { callbacks.push(close); return unlisten; }),
    register: vi.fn(async () => "current-token"),
    release: vi.fn(async (_token: string): Promise<void> => undefined),
  };
  const attach = createWindowCloseGuardLifecycle(dependencies);
  const onClose = vi.fn(async (_token: string): Promise<void> => undefined);
  const onReady = vi.fn();
  const onError = vi.fn();
  return { callbacks, unlisten, dependencies, attach, onClose, onReady, onError };
}

describe("native close guard lifecycle", () => {
  it("only exposes an attached owner and clears it before native cleanup completes", async () => {
    const f = fixture();
    const changes: (string | null)[] = [];
    const unsubscribe = subscribeWindowOwner(() => changes.push(getWindowOwnerId()));
    const queued = deferred<string>();
    f.dependencies.register.mockImplementationOnce(() => queued.promise);
    const first = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.dependencies.register).toHaveBeenCalledOnce());
    first();
    queued.resolve("stale");
    const second = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(getWindowOwnerId()).toBe("current-token"));
    first();
    second();
    expect(getWindowOwnerId()).toBeNull();
    expect(changes).toEqual(["current-token", null]);
    unsubscribe();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledTimes(2));
  });

  it("skips a StrictMode mount disposed before asynchronous setup begins", async () => {
    const f = fixture();
    f.attach(f.onClose, f.onReady, f.onError)();
    const cleanup = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.onReady).toHaveBeenCalledOnce());
    expect(f.dependencies.register).toHaveBeenCalledOnce();
    await f.callbacks[0]?.();
    expect(f.onClose).toHaveBeenCalledWith("current-token");
    cleanup();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledWith("current-token"));
  });

  it("never registers a disposed listener that finishes after its replacement mounts", async () => {
    const f = fixture();
    const listening = deferred<() => void>();
    f.dependencies.listen.mockImplementationOnce(async () => listening.promise);
    const cleanupOld = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.dependencies.listen).toHaveBeenCalledOnce());
    cleanupOld();
    const cleanupNew = f.attach(f.onClose, f.onReady, f.onError);
    listening.resolve(f.unlisten);
    await vi.waitFor(() => expect(f.onReady).toHaveBeenCalledOnce());
    expect(f.dependencies.register).toHaveBeenCalledOnce();
    expect(f.dependencies.release).not.toHaveBeenCalled();
    expect(f.unlisten).toHaveBeenCalledOnce();
    cleanupNew();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledOnce());
  });

  it("waits for an in-flight old registration and its release before issuing a new token", async () => {
    const f = fixture();
    const registration = deferred<string>();
    const release = deferred<void>();
    f.dependencies.register.mockImplementationOnce(async () => registration.promise);
    f.dependencies.release.mockImplementationOnce(async () => release.promise);
    const cleanupOld = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.dependencies.register).toHaveBeenCalledOnce());
    cleanupOld();
    const cleanupNew = f.attach(f.onClose, f.onReady, f.onError);
    registration.resolve("old-token");
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledWith("old-token"));
    expect(f.dependencies.register).toHaveBeenCalledOnce();
    expect(f.onReady).not.toHaveBeenCalled();
    release.resolve();
    await vi.waitFor(() => expect(f.onReady).toHaveBeenCalledOnce());
    await f.callbacks[0]?.();
    expect(f.onClose).not.toHaveBeenCalled();
    await f.callbacks[1]?.();
    expect(f.onClose).toHaveBeenCalledWith("current-token");
    cleanupOld(); // Stale/repeated cleanup cannot release the current token.
    expect(f.dependencies.release).toHaveBeenCalledTimes(1);
    cleanupNew();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledTimes(2));
  });

  it("coalesces repeated close events and allows another attempt after cancellation", async () => {
    const f = fixture();
    const confirmation = deferred<void>();
    f.onClose.mockImplementationOnce(async () => confirmation.promise);
    const cleanup = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.onReady).toHaveBeenCalledOnce());
    const first = f.callbacks[0]?.();
    await f.callbacks[0]?.();
    expect(f.onClose).toHaveBeenCalledOnce();
    confirmation.resolve();
    await first;
    await f.callbacks[0]?.();
    expect(f.onClose).toHaveBeenCalledTimes(2);
    cleanup();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledOnce());
  });

  it("reports registration failure, removes its listener and permits a later mount", async () => {
    const f = fixture();
    const error = new Error("registration failed");
    f.dependencies.register.mockRejectedValueOnce(error);
    const cleanupOld = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.onError).toHaveBeenCalledWith(error));
    expect(f.unlisten).toHaveBeenCalledOnce();
    cleanupOld();
    const cleanupNew = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.onReady).toHaveBeenCalledOnce());
    cleanupNew();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledOnce());
  });

  it("keeps a failed close retryable without replacing the registered token", async () => {
    const f = fixture();
    const error = new Error("close failed");
    f.onClose.mockRejectedValueOnce(error);
    const cleanup = f.attach(f.onClose, f.onReady, f.onError);
    await vi.waitFor(() => expect(f.onReady).toHaveBeenCalledOnce());
    await f.callbacks[0]?.();
    expect(f.onError).toHaveBeenCalledWith(error);
    await f.callbacks[0]?.();
    expect(f.onClose).toHaveBeenCalledTimes(2);
    expect(f.dependencies.register).toHaveBeenCalledOnce();
    cleanup();
    await vi.waitFor(() => expect(f.dependencies.release).toHaveBeenCalledOnce());
  });
});
