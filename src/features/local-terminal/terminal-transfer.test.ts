import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands, type TerminalTransferSnapshot } from "../../lib/ipc/bindings";
import { TransferObserver, transferActive } from "./terminal-transfer";

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    constructor(readonly onmessage: (event: TerminalTransferSnapshot) => void) {}
  },
}));
vi.mock("../../lib/ipc/bindings", () => ({
  commands: {
    subscribeTerminalTransfer: vi.fn(),
    unsubscribeTerminalTransfer: vi.fn(),
    cancelTerminalTransfer: vi.fn(),
    transferTerminalFile: vi.fn(),
  },
}));

const snapshot = (sequence: number, status: TerminalTransferSnapshot["status"] = { kind: "running" }): TerminalTransferSnapshot =>
  ({ sessionId: "ssh", transferId: "transfer", sequence, receive: true, protocol: "Ymodem", bytes: String(sequence * 128), status });
const subscribe = vi.mocked(commands.subscribeTerminalTransfer);
const detach = vi.mocked(commands.unsubscribeTerminalTransfer);
const flush = () => new Promise((done) => setTimeout(done, 0));

describe("Terminal file transfer view", () => {
  beforeEach(() => {
    detach.mockResolvedValue({ status: "ok", data: null });
    vi.stubGlobal("requestAnimationFrame", vi.fn((cb: FrameRequestCallback) => setTimeout(() => cb(0), 0)));
    vi.stubGlobal("cancelAnimationFrame", clearTimeout);
  });
  afterEach(() => {
    expect(commands.cancelTerminalTransfer).not.toHaveBeenCalled();
    expect(commands.transferTerminalFile).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
    vi.resetAllMocks();
  });

  it("cannot regress from an early completion to the older subscription snapshot", async () => {
    const completed = snapshot(8, { kind: "completed", location: "test.bin" });
    subscribe.mockImplementationOnce(async (_session, _task, _id, channel) => {
      channel.onmessage(completed);
      return { status: "ok", data: snapshot(7) };
    });
    const update = vi.fn();
    const stop = new TransferObserver().watch("ssh", "transfer", update, vi.fn());
    await flush();
    expect(update).toHaveBeenCalledExactlyOnceWith(completed);
    expect(subscribe).toHaveBeenCalledOnce();
    stop();
  });

  it("ignores obsolete views and coalesces rapid changes while a subscription is in flight", async () => {
    let release!: () => void;
    const gate = new Promise<void>((done) => { release = done; });
    const order: string[] = [];
    subscribe.mockImplementationOnce(async () => {
      await gate;
      order.push("first");
      return { status: "ok", data: snapshot(2) };
    });
    detach.mockImplementationOnce(async () => {
      order.push("detach");
      return { status: "ok", data: null };
    });
    const last = snapshot(400, { kind: "cancelled" });
    subscribe.mockImplementationOnce(async () => {
      order.push("latest");
      return { status: "ok", data: last };
    });
    const observer = new TransferObserver();
    const update = vi.fn();
    for (let i = 0; i < 40; i++) observer.watch("ssh", "transfer", update, vi.fn())();
    const stop = observer.watch("ssh", "transfer", update, vi.fn());
    expect(subscribe).toHaveBeenCalledOnce();
    release();
    await flush();
    subscribe.mock.calls[0]?.[3].onmessage(snapshot(3));
    expect(update).toHaveBeenCalledExactlyOnceWith(last);
    expect(order).toEqual(["first", "detach", "latest"]);
    expect(subscribe).toHaveBeenCalledTimes(2);
    stop();
  });

  it("re-arms only after a notification, taking a complete terminal snapshot after a gap", async () => {
    const final = snapshot(85, { kind: "completed", location: "test.bin" });
    final.bytes = "18014398509481984";
    subscribe.mockResolvedValueOnce({ status: "ok", data: snapshot(1) })
      .mockResolvedValueOnce({ status: "ok", data: final });
    const update = vi.fn();
    const stop = new TransferObserver().watch("ssh", "transfer", update, vi.fn());
    await flush();
    expect(subscribe).toHaveBeenCalledOnce();
    subscribe.mock.calls[0]?.[3].onmessage(snapshot(2));
    await flush();
    expect(update.mock.calls.map(([value]) => value.sequence)).toEqual([1, 2, 85]);
    expect(update).toHaveBeenLastCalledWith(final);
    expect(transferActive(final)).toBe(false);
    expect(transferActive(snapshot(2, { kind: "stopping" }))).toBe(true);
    stop();
  });

  it("displays a disconnected state without polling or repeating an operation", async () => {
    const error = new Error("offline");
    subscribe.mockRejectedValueOnce(error);
    const fail = vi.fn();
    const stop = new TransferObserver().watch("ssh", "transfer", vi.fn(), fail);
    await flush();
    expect(fail).toHaveBeenCalledExactlyOnceWith(error);
    expect(subscribe).toHaveBeenCalledOnce();
    stop();
  });

  it("restores a result produced while detached once, and ignores it after explicit dismissal", () => {
    const previous = snapshot(3, { kind: "cancelled" });
    const dialog = new TransferObserver();
    expect(dialog.restore(previous)).toBeNull();
    const completed = { ...snapshot(2001, { kind: "completed", location: "sent.bin" }), transferId: "new", receive: false };
    expect(dialog.restore(completed)).toEqual(completed);
    expect(dialog.claimSent(completed)).toBe(true);
    expect(dialog.restore({ ...completed })).toEqual(completed);
    expect(dialog.claimSent({ ...completed })).toBe(false);
    expect(new TransferObserver().restore(completed)).toBeNull();

    const existing = new TransferObserver();
    expect(existing.restore(snapshot(1))).toEqual(snapshot(1));
    expect(existing.restore(previous)).toEqual(previous);
    expect(existing.claimSent(previous)).toBe(false);
  });

  it("cancels a pending re-arm when hidden and reads only the latest result on reattachment", async () => {
    const done = snapshot(2003, { kind: "completed", location: "saved.bin" });
    subscribe.mockResolvedValueOnce({ status: "ok", data: snapshot(1) })
      .mockResolvedValueOnce({ status: "ok", data: done });
    const observer = new TransferObserver();
    const update = vi.fn();
    const stop = observer.watch("ssh", "transfer", update, vi.fn());
    await flush();
    subscribe.mock.calls[0]?.[3].onmessage(snapshot(2));
    stop();
    await flush();
    expect(subscribe).toHaveBeenCalledOnce();
    const detachAgain = observer.watch("ssh", "transfer", update, vi.fn());
    await flush();
    expect(update.mock.calls.map(([value]) => value.sequence)).toEqual([1, 2, 2003]);
    expect(subscribe).toHaveBeenCalledTimes(2);
    detachAgain();
  });

  it("can reattach to a failed transfer after losing its subscription, without polling or restarting", async () => {
    const failed = snapshot(7, { kind: "failed", error: { code: "terminal.closed", message: "连接已断开", retryable: false, requestId: "fixture", field: null } });
    subscribe.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({ status: "ok", data: failed });
    const observer = new TransferObserver();
    const update = vi.fn();
    const fail = vi.fn();
    const stop = observer.watch("ssh", "transfer", update, fail);
    await flush();
    expect(fail).toHaveBeenCalledOnce();
    expect(update).not.toHaveBeenCalled();
    expect(subscribe).toHaveBeenCalledOnce();
    stop();
    const detachAgain = observer.watch("ssh", "transfer", update, fail);
    await flush();
    expect(update).toHaveBeenCalledExactlyOnceWith(failed);
    expect(subscribe).toHaveBeenCalledTimes(2);
    detachAgain();
  });
});
