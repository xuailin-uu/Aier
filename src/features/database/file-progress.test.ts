import { beforeEach, expect, it, vi } from "vitest";
import type { DatabaseFileTaskFrame } from "../../lib/ipc/bindings";
import { activeFilePosition, cancelFilePosition, observeFileTask } from "./file-progress";

const mocks = vi.hoisted(() => ({
  feeds: [] as Array<{onmessage: (frame: DatabaseFileTaskFrame) => void}>,
  position: vi.fn(), cancel: vi.fn(), resume: vi.fn(), detach: vi.fn(), release: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  Channel: class {
    onmessage = vi.fn();
    constructor() { mocks.feeds.push(this); }
  },
}));
vi.mock("../../lib/ipc/bindings", () => ({
  commands: {cancelDatabaseFileTask: mocks.cancel, resumeDatabaseFileTask: mocks.resume, detachDatabaseFileTask: mocks.detach},
}));
vi.mock("../../lib/workspace-resources", () => ({ readPageMetadata: mocks.position, acquireWorkspaceLease: () => mocks.release }));

const snapshot = (sequence: number, terminal = false): DatabaseFileTaskFrame => ({
  taskId: "file", sequence, phase: terminal ? "completed" : "executing",
  bytesProcessed: sequence, totalBytes: null, statementsCompleted: 0, statementsTotal: null,
  rowsExported: 0, failedLine: null, partial: false, terminal,
  outcome: terminal ? "completed" : null, error: null,
});
beforeEach(() => {
  mocks.feeds.length = 0;
  vi.clearAllMocks();
  mocks.detach.mockResolvedValue({ status: "ok", data: null });
});

it("delivers a terminal event only once when the reattach snapshot arrives later", async () => {
  const receive = vi.fn(), failed = vi.fn();
  mocks.resume.mockImplementationOnce(async () => {
    const channel = mocks.feeds[0]!;
    channel.onmessage({ ...snapshot(99), taskId: "other" });
    channel.onmessage(snapshot(5));
    channel.onmessage(snapshot(7, true));
    return { status: "ok", data: snapshot(6) };
  });
  const stop = observeFileTask("file", null, receive, failed);
  await vi.waitFor(() => expect(mocks.release).toHaveBeenCalledOnce());
  mocks.feeds[0]!.onmessage(snapshot(8, true));
  expect(receive.mock.calls.map(([frame]) => frame.sequence)).toEqual([5, 7]);
  stop(); stop();
  await vi.waitFor(() => expect(mocks.release).toHaveBeenCalledTimes(2));
  expect(mocks.detach).not.toHaveBeenCalled();
  expect(failed).not.toHaveBeenCalled();
});

it("finishes late attachment and detaches only the old ticket before the new view requests the same task", async () => {
  let finish: (() => void) | undefined;
  const old = vi.fn(), current = vi.fn(), failed = vi.fn();
  mocks.resume.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({status: "ok", data: snapshot(3)});
  })).mockResolvedValueOnce({status: "ok", data: snapshot(4)});
  const first = observeFileTask("file", null, old, failed);
  await vi.waitFor(() => expect(mocks.resume).toHaveBeenCalledOnce());
  first();
  const second = observeFileTask("file", null, current, failed);
  finish?.();
  await vi.waitFor(() => expect(current).toHaveBeenCalledWith(snapshot(4)));
  mocks.feeds[0]!.onmessage(snapshot(8));
  expect(old).not.toHaveBeenCalled();
  expect(mocks.detach).toHaveBeenCalledExactlyOnceWith("file", mocks.resume.mock.calls[0]![1]);
  expect(mocks.resume.mock.calls[1]![1]).not.toBe(mocks.resume.mock.calls[0]![1]);
  expect(mocks.detach.mock.invocationCallOrder[0]).toBeLessThan(mocks.resume.mock.invocationCallOrder[1]!);
  expect(failed).not.toHaveBeenCalled();
  second();
  await vi.waitFor(() => expect(mocks.release).toHaveBeenCalledTimes(4));
});

it("distinguishes unknown task IDs from a temporary progress failure", async () => {
  const failed = vi.fn(), receive = vi.fn();
  mocks.resume.mockResolvedValueOnce({status: "error", error: {code: "database.not_found", message: "找不到任务"}});
  const close = observeFileTask("file", null, receive, failed);
  await vi.waitFor(() => expect(failed).toHaveBeenCalledWith("找不到任务", "database.not_found"));
  close();
  await vi.waitFor(() => expect(mocks.release).toHaveBeenCalledTimes(2));
  expect(mocks.detach).not.toHaveBeenCalled();
  expect(receive).not.toHaveBeenCalled();
});


it("keeps an unconfirmed transfer protected and closes a detached task exactly once after retry", async () => {
  const file = {taskId: "detached", notified: false};
  mocks.position.mockReturnValue({file});
  mocks.cancel.mockResolvedValueOnce({status: "error", error: {code: "database.cancel_unconfirmed"}})
    .mockResolvedValueOnce({status: "ok", data: null});
  const current = activeFilePosition()!;
  expect(current).toBe(file);
  await expect(cancelFilePosition(current)).rejects.toMatchObject({code: "database.cancel_unconfirmed"});
  expect(activeFilePosition()).toBe(file);
  await cancelFilePosition(current);
  expect(activeFilePosition()).toBeNull();
  await cancelFilePosition(current);
  expect(mocks.cancel).toHaveBeenCalledTimes(2);
  expect(mocks.cancel).toHaveBeenCalledWith("detached");
});

it("does not cancel completed work and accepts a task finishing while confirmation is open", async () => {
  mocks.position.mockReturnValue({file: {taskId: "done", notified: true}});
  expect(activeFilePosition()).toBeNull();
  mocks.position.mockReturnValue({file: {taskId: "racing", notified: false}});
  mocks.cancel.mockResolvedValueOnce({status: "error", error: {code: "database.not_found"}});
  await cancelFilePosition(activeFilePosition()!);
  expect(mocks.cancel).toHaveBeenCalledExactlyOnceWith("racing");
  expect(activeFilePosition()).toBeNull();
});
