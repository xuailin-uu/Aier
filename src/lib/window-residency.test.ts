import { describe, expect, it, vi } from "vitest";
import { createDraftExitReceipt, createWindowReporter } from "./window-residency";
import type { WindowReport, WindowResources } from "./ipc/bindings";

const idle: WindowResources = {
  activeViews: 0, retainedViews: 0, emptyContainers: 0,
  consumers: 0, dirty: 0, pending: 0, settingsBlocked: 0,
  settings: false, composing: false, guarded: false, prepared: true,
};

function hold() {
  let resolve!: (ok: boolean) => void;
  const promise = new Promise<boolean>(done => { resolve = done; });
  return { promise, resolve };
}

describe("window residency handshake", () => {
  it("coalesces pending work and reads the latest approval when rechecking", async () => {
    let current = idle;
    const sent: WindowReport[] = [];
    const barrier = hold();
    const reporter = createWindowReporter(() => current, async (_id, value) => {
      sent.push(value);
      return sent.length === 1 ? barrier.promise : true;
    });
    reporter.begin("owner", "first");
    reporter.review("outdated", 1);
    for (let i = 0; i < 1000; i++) reporter.changed();
    reporter.review("first", 1);
    current = { ...idle, composing: true, prepared: false };
    reporter.changed();
    expect(sent).toHaveLength(1);
    barrier.resolve(true);
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]).toEqual({ generation: "first", revision: 2, review: 1, resources: current });
    current = idle;
    reporter.changed();
    reporter.changed();
    await vi.waitFor(() => expect(sent).toHaveLength(3));
    expect(sent[2]?.resources.prepared).toBe(true);
  });

  it("stops stale callbacks and ignores the last reply from the old native generation", async () => {
    const first = hold();
    const send = vi.fn(async (id: string) => id === "old" ? first.promise : true);
    const reporter = createWindowReporter(() => idle, send);
    reporter.begin("old", "one");
    reporter.begin("new", "two");
    first.resolve(false);
    await first.promise;
    reporter.review("one", 1);
    reporter.review("two", 1);
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(3));
    reporter.stop();
    reporter.review("two", 1);
    reporter.changed();
    expect(send).toHaveBeenCalledTimes(3);
  });

  it("keeps an IPC error recoverable without polling or replaying approvals", async () => {
    const send = vi.fn().mockRejectedValueOnce(new Error("ipc disconnected")).mockResolvedValue(true);
    const reporter = createWindowReporter(() => idle, send);
    reporter.begin("main", "test");
    await Promise.resolve();
    expect(send).toHaveBeenCalledTimes(1);
    reporter.changed();
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    reporter.changed();
    expect(send).toHaveBeenCalledTimes(2);
  });
});


it("retries lost host acknowledgements after local consumption and coalesces simultaneous events", async () => {
  const take = vi.fn().mockRejectedValueOnce(new Error("transient")).mockResolvedValueOnce(true);
  const show = vi.fn();
  const confirm = createDraftExitReceipt(() => "owner", take, show);
  confirm("first");
  confirm(null);
  expect(take).toHaveBeenCalledOnce();
  await vi.waitFor(() => { confirm(null); expect(show).toHaveBeenCalledOnce(); });
  confirm("first");
  expect(take.mock.calls).toEqual([["owner", "first"], ["owner", "first"]]);
  expect(show).toHaveBeenCalledExactlyOnceWith("owner");
});

it("never forwards a previous window's late exit receipt to its replacement", async () => {
  let id = "first";
  const delayed = hold();
  const take = vi.fn().mockReturnValueOnce(delayed.promise).mockResolvedValueOnce(false);
  const show = vi.fn();
  const confirm = createDraftExitReceipt(() => id, take, show);
  confirm("previous");
  id = "next";
  confirm(null);
  confirm("current");
  delayed.resolve(true);
  await delayed.promise;
  expect(take.mock.calls).toEqual([["first", "previous"], ["next", "current"]]);
  expect(show).not.toHaveBeenCalled();
});
