import { StrictMode, act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../test/react-commit-host";
import type { SettingsOperationSnapshot } from "./ipc/bindings";
import { useSettingsOperation } from "./settings-operation";
import {
  forgetHostedSettingsOperation, getHostedSettingsOperations, getWorkspaceResourceCounts, setNativeWindowVisible,
} from "./workspace-resources";

const host = vi.hoisted(() => ({
  startSettingsOperation: vi.fn(), readSettingsOperation: vi.fn(), cancelSettingsOperation: vi.fn(), releaseSettingsOperation: vi.fn(),
}));
vi.mock("./ipc/bindings", () => ({ commands: host }));
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));
const completed = vi.fn();
const running: SettingsOperationSnapshot = {
  revision: 1, status: "running", result: null, models: [], modelIds: [], testing: [],
  error: null, progress: { kind: "deviceCode", value: "fixture-code" },
};
const success: SettingsOperationSnapshot = {
  ...running, revision: 2, status: "completed", result: { kind: "providerLogin", value: "fixture-id" }, progress: null,
};
const request = { kind: "providerLogin", request: {
  sessionId: "session", providerId: null, name: "private-draft-name", icon: null, service: "codex",
} } as const;
const ok = (data: unknown) => ({ status: "ok", data });
let operation: ReturnType<typeof useSettingsOperation>;
let root: ReturnType<typeof createCommitHost>["root"];
function Consumer() {
  operation = useSettingsOperation("/settings/ai/providers", ["providerLogin"], completed);
  return null;
}
const render = () => act(async () => root.render(<StrictMode><Consumer /></StrictMode>));
beforeEach(() => {
  root = createCommitHost().root;
  vi.resetAllMocks();
  host.startSettingsOperation.mockResolvedValue(ok(null));
  host.cancelSettingsOperation.mockResolvedValue(ok(null));
  host.releaseSettingsOperation.mockResolvedValue(ok(true));
});
afterEach(async () => {
  await act(async () => root.unmount());
  getHostedSettingsOperations().forEach(forgetHostedSettingsOperation);
  setNativeWindowVisible(true);
  vi.unstubAllGlobals();
  expect(getWorkspaceResourceCounts().pending).toBe(0);
  expect(getWorkspaceResourceCounts().consumers).toBe(0);
});

it("submits once, detaches without cancellation and consumes completion only once after a fresh mount", async () => {
  let resolveOld!: (data: unknown) => void;
  host.readSettingsOperation.mockResolvedValueOnce(ok(running))
    .mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }))
    .mockResolvedValue(ok(success));
  await render();
  await act(async () => {
    const first = operation.start(request);
    expect(await operation.start(request)).toBe(false);
    expect(await first).toBe(true);
  });
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
  const key = host.startSettingsOperation.mock.calls[0]![0];
  expect(host.readSettingsOperation).toHaveBeenLastCalledWith(key, 1);
  expect(operation.pending).toBe(true);
  expect(operation.value?.progress).toEqual(running.progress);
  expect(JSON.stringify(getHostedSettingsOperations())).not.toMatch(/private-draft-name|fixture-code/);
  await act(async () => operation.setOpen(false));
  expect(host.cancelSettingsOperation).not.toHaveBeenCalled();
  await act(async () => { setNativeWindowVisible(false); root.render(null); });
  resolveOld(ok(success));
  await Promise.resolve();
  expect(completed).not.toHaveBeenCalled();
  await act(async () => setNativeWindowVisible(true));
  await render();
  expect(host.readSettingsOperation).toHaveBeenLastCalledWith(key, null);
  expect(operation.pending).toBe(false);
  expect(operation.entry?.open).toBe(false);
  expect(completed).toHaveBeenCalledOnce();
  await act(async () => root.render(null));
  await render();
  expect(completed).toHaveBeenCalledOnce();
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
  expect(host.cancelSettingsOperation).not.toHaveBeenCalled();
  await act(async () => { expect(await operation.release()).toBe(true); });
  expect(host.releaseSettingsOperation).toHaveBeenCalledExactlyOnceWith(key, 2);
  expect(getHostedSettingsOperations()).toHaveLength(0);
});

it("recovers a lost admission response by key without resubmission, and explicit cancellation awaits the real terminal revision", async () => {
  const cancelled = { ...success, status: "cancelled", result: null };
  host.startSettingsOperation.mockRejectedValueOnce(new Error("lost response"));
  host.readSettingsOperation.mockResolvedValueOnce(ok(running)).mockResolvedValueOnce(ok(running))
    .mockImplementationOnce(() => new Promise(() => {})).mockResolvedValue(ok(cancelled));
  await render();
  await act(async () => { expect(await operation.start(request)).toBe(true); });
  const key = host.startSettingsOperation.mock.calls[0]![0];
  expect(host.readSettingsOperation).toHaveBeenNthCalledWith(1, key, null);
  expect(await operation.release()).toBe(false);
  await act(async () => { await operation.cancel(); });
  expect(host.cancelSettingsOperation).toHaveBeenCalledExactlyOnceWith(key);
  expect(operation.value?.status).toBe("cancelled");
  expect(completed).toHaveBeenCalledOnce();
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
});

it("does not authorize a retry after an unreadable receipt and can reattach read-only", async () => {
  host.readSettingsOperation.mockRejectedValueOnce(new Error("read failed")).mockResolvedValue(ok(success));
  await render();
  await act(async () => { await operation.start(request); });
  expect(getWorkspaceResourceCounts().consumers).toBe(1);
  await act(async () => { expect(await operation.start(request)).toBe(false); });
  expect(getWorkspaceResourceCounts().consumers).toBe(0);
  expect(completed).toHaveBeenCalledOnce();
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
});

it("retains the exact operation after losing both admission and recovery replies", async () => {
  host.startSettingsOperation.mockRejectedValueOnce(new Error("lost admission"));
  host.readSettingsOperation.mockRejectedValueOnce(new Error("lost first lookup"))
    .mockRejectedValueOnce(new Error("lost reattachment")).mockResolvedValue(ok(success));
  await render();
  await act(async () => { expect(await operation.start(request)).toBe(false); });
  const identity = host.startSettingsOperation.mock.calls[0]![0];
  expect(operation.entry?.key).toEqual(identity);
  expect(getWorkspaceResourceCounts().consumers).toBe(1);
  await act(async () => { operation.reconnect(); });
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
  expect(host.readSettingsOperation).toHaveBeenLastCalledWith(identity, null);
  expect(operation.pending).toBe(false);
  expect(completed).toHaveBeenCalledOnce();
});

it("does not erase the new consumer's receipt when a previous read is displaced", async () => {
  host.readSettingsOperation.mockResolvedValueOnce({ status: "error", error: { code: "settings.operation_detached" } })
    .mockResolvedValue(ok(success));
  await render();
  await act(async () => { await operation.start(request); });
  expect(getHostedSettingsOperations()).toHaveLength(1);
  expect(completed).not.toHaveBeenCalled();
  await act(async () => root.render(null));
  await render();
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
  expect(completed).toHaveBeenCalledOnce();
});

it("appends contiguous upload updates, restores a complete report after detaching and cancels only on request", async () => {
  function Uploads() {
    operation = useSettingsOperation("/files/drafts", ["cloudUpload"], completed);
    return null;
  }
  const items = [0, 1, 2].map(index => ({ index, name: "fixture-" + index, bytes: 1, document: null, error: null }));
  const frame = (revision: number, count: number, full = false): SettingsOperationSnapshot => {
    const progress = {
      total: 4, completed: count, uploaded: count, failed: 0,
      totalBytes: 4, uploadedBytes: count, item: items[count - 1] ?? null,
    };
    return {
      ...running, revision, progress: { kind: "upload", value: progress },
      result: full ? { kind: "cloudUpload", value: { items: items.slice(0, count), progress } } : null,
    };
  };
  const upload = <StrictMode><Uploads /></StrictMode>;
  host.readSettingsOperation.mockResolvedValueOnce(ok(frame(2, 1, true)))
    .mockResolvedValueOnce(ok(frame(3, 2)))
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce(ok(frame(6, 3, true)))
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce(ok({ ...frame(7, 3, true), status: "cancelled", progress: null }));
  await act(async () => root.render(upload));
  await act(async () => {
    expect(await operation.start({ kind: "cloudUpload", request: {
      libraryId: crypto.randomUUID(), request: { parentId: null, directory: false },
    } })).toBe(true);
  });
  expect(operation.value?.result).toMatchObject({ kind: "cloudUpload", value: { items: items.slice(0, 2) } });
  expect(JSON.stringify(getHostedSettingsOperations())).not.toContain("fixture-");
  const key = operation.entry?.key;
  await act(async () => root.render(null));
  expect(host.cancelSettingsOperation).not.toHaveBeenCalled();
  await act(async () => root.render(upload));
  expect(host.readSettingsOperation).toHaveBeenNthCalledWith(4, key, null);
  expect(operation.value?.result).toMatchObject({ kind: "cloudUpload", value: { items } });
  await act(async () => operation.cancel());
  expect(operation.value?.status).toEqual("cancelled");
  expect(operation.value?.result).toMatchObject({ kind: "cloudUpload", value: { items } });
  expect(host.startSettingsOperation).toHaveBeenCalledOnce();
  expect(host.cancelSettingsOperation).toHaveBeenCalledExactlyOnceWith(key);
  expect(completed).toHaveBeenCalledOnce();
});
