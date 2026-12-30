import { QueryClient } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, type DirectoryListing } from "../../lib/ipc/bindings";
import { MAX_DIRECTORY_HISTORY, RemoteDirectories } from "./remote-directories";

vi.mock("../../lib/ipc/bindings", () => ({ commands: { listRemoteDirectoryEntries: vi.fn() } }));
const list = vi.mocked(commands.listRemoteDirectoryEntries);
const ok = (data: DirectoryListing = { entries: [], parent: null }) => ({ status: "ok" as const, data });

describe("remote directory snapshots", () => {
  beforeEach(() => { list.mockReset().mockResolvedValue(ok()); });

  it("shares pending reads, rechecks a hit and never crosses session boundaries", async () => {
    const client = new QueryClient();
    const a = new RemoteDirectories(client, "a");
    const b = new RemoteDirectories(client, "b");
    await Promise.all([a.read("/"), a.read("/")]);
    expect(list).toHaveBeenCalledTimes(1);
    expect(a.snapshot("/")).toEqual(ok().data);
    expect(b.snapshot("/")).toBeUndefined();
    await a.read("/");
    await b.read("/");
    expect(list).toHaveBeenCalledTimes(3);
    a.invalidate();
    expect(a.snapshot("/")).toBeUndefined();
    expect(b.snapshot("/")).toBeDefined();
    b.invalidate();
    expect(client.getQueryCache().getAll()).toHaveLength(0);
  });

  it("does not let a pre-write response repopulate a cleared session", async () => {
    const dirs = new RemoteDirectories(new QueryClient(), "a");
    let resolve!: (result: ReturnType<typeof ok>) => void;
    const pending = new Promise<ReturnType<typeof ok>>(done => { resolve = done; });
    list.mockReturnValueOnce(pending);
    const old = dirs.read("/x").catch(() => undefined);
    dirs.invalidate();
    await dirs.read("/x");
    resolve(ok({ parent: { directoryRef: "/", displayPath: "/" }, entries: [] }));
    await old;
    expect(dirs.snapshot("/x")?.parent).toBeNull();
  });

  it("requires opt-in per session, clears both mode transitions and reports unavailable readers", async () => {
    const dirs = new RemoteDirectories(new QueryClient(), "a");
    await dirs.read("/");
    expect(list).toHaveBeenLastCalledWith({ sessionId: "a", path: "/", accelerated: false });
    dirs.setAccelerated(true);
    expect(dirs.snapshot("/")).toBeUndefined();
    list.mockRejectedValueOnce(new Error("unsupported"));
    await expect(dirs.read("/")).rejects.toThrow("unsupported");
    expect(list).toHaveBeenCalledTimes(2);
    expect(list).toHaveBeenLastCalledWith({ sessionId: "a", path: "/", accelerated: true });
    await dirs.read("/");
    dirs.setAccelerated(false);
    expect(dirs.snapshot("/")).toBeUndefined();
    expect(dirs.accelerated).toBe(false);
  });

  it("drops a snapshot if validation fails", async () => {
    const dirs = new RemoteDirectories(new QueryClient(), "a");
    await dirs.read("/");
    list.mockRejectedValueOnce(new Error("denied"));
    await expect(dirs.read("/")).rejects.toThrow("denied");
    expect(dirs.snapshot("/")).toBeUndefined();
  });

  it("evicts old snapshots without truncating oversized results", async () => {
    const dirs = new RemoteDirectories(new QueryClient(), "a");
    for (let i = 0; i <= MAX_DIRECTORY_HISTORY; i++) await dirs.read("/" + i);
    expect(dirs.snapshot("/0")).toBeUndefined();
    expect(dirs.snapshot("/1")).toBeDefined();
    const huge = { entries: [], parent: { directoryRef: "/", displayPath: "x".repeat(1_400_000) } };
    list.mockResolvedValueOnce(ok(huge));
    expect(await dirs.read("/huge")).toEqual(huge);
    expect(dirs.snapshot("/huge")).toBeUndefined();
  });
});
