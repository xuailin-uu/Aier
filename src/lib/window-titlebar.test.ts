import { describe, expect, it, vi } from "vitest";
import { createWindowTitlebarController } from "./window-titlebar";

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => { resolve = done; });
  return { promise, resolve };
}

function fixture() {
  const setDecorations = vi.fn(async (_decorated: boolean) => {});
  const update = createWindowTitlebarController(setDecorations);
  const observer = { changed: vi.fn(), failed: vi.fn() };
  return { setDecorations, update, observer };
}

describe("horizontal window titlebar ownership", () => {
  it("hides the native frame and restores it when leaving horizontal navigation", async () => {
    const f = fixture();
    f.update(true, f.observer);
    expect(f.observer.changed).toHaveBeenLastCalledWith(false);
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(true));
    expect(f.setDecorations).toHaveBeenCalledWith(false);
    f.update(false, f.observer);
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(false));
    expect(f.setDecorations).toHaveBeenLastCalledWith(true);
  });

  it("coalesces StrictMode setup and cleanup before native work starts", async () => {
    const f = fixture();
    f.update(true, f.observer);
    f.update(false, f.observer);
    f.update(true, f.observer);
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(true));
    expect(f.setDecorations).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("waits for in-flight hiding before restoring a frame", async () => {
    const f = fixture();
    const hiding = deferred();
    f.setDecorations.mockImplementationOnce(() => hiding.promise);
    f.update(true, f.observer);
    await vi.waitFor(() => expect(f.setDecorations).toHaveBeenCalledOnce());
    f.update(false, f.observer);
    expect(f.setDecorations).toHaveBeenCalledOnce();
    hiding.resolve();
    await vi.waitFor(() => expect(f.setDecorations).toHaveBeenCalledTimes(2));
    expect(f.setDecorations.mock.calls).toEqual([[false], [true]]);
    expect(f.observer.changed).toHaveBeenLastCalledWith(false);
  });

  it("keeps only the latest target across many route changes", async () => {
    const f = fixture();
    const hiding = deferred();
    f.setDecorations.mockImplementationOnce(() => hiding.promise);
    f.update(true, f.observer);
    await vi.waitFor(() => expect(f.setDecorations).toHaveBeenCalledOnce());
    for (let index = 0; index < 100; index++) f.update(index % 2 === 1, f.observer);
    hiding.resolve();
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(true));
    expect(f.setDecorations).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("leaves the native frame intact when integration fails, without automatic retries", async () => {
    const f = fixture();
    const error = new Error("permission denied");
    f.setDecorations.mockRejectedValueOnce(error);
    f.update(true, f.observer);
    await vi.waitFor(() => expect(f.observer.failed).toHaveBeenCalledWith(error));
    expect(f.observer.changed).toHaveBeenLastCalledWith(false);
    expect(f.setDecorations).toHaveBeenCalledOnce();
    f.update(true, f.observer);
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(true));
  });

  it("keeps custom controls available if restoring the native frame fails", async () => {
    const f = fixture();
    f.update(true, f.observer);
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(true));
    const error = new Error("restore failed");
    f.setDecorations.mockRejectedValueOnce(error);
    f.update(false, f.observer);
    await vi.waitFor(() => expect(f.observer.failed).toHaveBeenCalledWith(error));
    expect(f.observer.changed).toHaveBeenLastCalledWith(true);
    expect(f.setDecorations).toHaveBeenCalledTimes(2);
    f.update(false, f.observer);
    await vi.waitFor(() => expect(f.observer.changed).toHaveBeenLastCalledWith(false));
  });
});
