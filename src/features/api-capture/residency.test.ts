import { beforeEach, expect, it, vi } from "vitest";
import type { CaptureNotice } from "../../lib/ipc/bindings";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { connectCapture, watchCaptureTab } from "./api";

const host = vi.hoisted(() => ({
  detachApiCapture: vi.fn(), disconnectApiCapture: vi.fn(), closeDetachedApiCapture: vi.fn(),
  subscribeApiCapture: vi.fn(), acknowledgeApiCapture: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({isTauri: () => true, Channel: class { onmessage = vi.fn(); }}));
vi.mock("../../lib/ipc/bindings", () => ({ commands: host }));
vi.mock("../../lib/window-close-guard", () => ({ getWindowOwnerId: () => "app" }));
vi.mock("../../lib/workspace-resources", () => ({ acquireWorkspaceLease: () => vi.fn() }));

beforeEach(() => {
  for (const mock of Object.values(host)) mock.mockReset().mockResolvedValue({status: "ok", data: null});
  useWorkspaceTabsStore.getState().closeAllTabs();
});

it("serializes a delayed detach before subscribe, then stops explicitly on tab closure", async () => {
  const receive = vi.fn(), failed = vi.fn();
  const tabs = useWorkspaceTabsStore.getState();
  tabs.openTab("/api");
  const release = watchCaptureTab(failed);
  let finish: (() => void) | undefined;
  host.subscribeApiCapture.mockResolvedValueOnce({status: "ok", data: "old"}).mockResolvedValueOnce({status: "ok", data: "current"});
  host.detachApiCapture.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({status: "ok", data: null});
  }));
  const first = connectCapture(receive, failed);
  await vi.waitFor(() => expect(host.subscribeApiCapture).toHaveBeenCalledOnce());
  first(); first();
  const second = connectCapture(receive, failed);
  await vi.waitFor(() => expect(host.detachApiCapture).toHaveBeenCalledExactlyOnceWith("old"));
  expect(host.subscribeApiCapture).toHaveBeenCalledOnce();
  expect(host.disconnectApiCapture).not.toHaveBeenCalled();
  finish?.();
  await vi.waitFor(() => expect(host.subscribeApiCapture).toHaveBeenCalledTimes(2));
  const notice: CaptureNotice = {
    sessionId:"current", sequence:1, status:{running:true, paused:false, systemProxy:false, address:"127.0.0.1:38001", count:1, evicted:0, revision:2, error:null},
  };
  host.subscribeApiCapture.mock.calls[0]![0].onmessage({...notice,sessionId:"old"});
  host.subscribeApiCapture.mock.calls[1]![0].onmessage(notice);
  await vi.waitFor(() => expect(host.acknowledgeApiCapture).toHaveBeenCalledExactlyOnceWith("current", 1));
  expect(receive).toHaveBeenCalledExactlyOnceWith(notice);
  second();
  tabs.closeAllTabs();
  await vi.waitFor(() => expect(host.closeDetachedApiCapture).toHaveBeenCalledExactlyOnceWith("app"));
  expect(host.detachApiCapture).toHaveBeenCalledTimes(2);
  expect(failed).not.toHaveBeenCalled();
  release();
});

it("does not start or disconnect a consumer removed by StrictMode before first attach", async () => {
  const stop = connectCapture(vi.fn(), vi.fn());
  stop();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(host.subscribeApiCapture).not.toHaveBeenCalled();
  expect(host.disconnectApiCapture).not.toHaveBeenCalled();
});

