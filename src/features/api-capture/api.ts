import { getWindowOwnerId } from "../../lib/window-close-guard";
import { acquireWorkspaceLease } from "../../lib/workspace-resources";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { Channel, isTauri } from "@tauri-apps/api/core";
import { commands, type AppErrorDto, type CaptureNotice } from "../../lib/ipc/bindings";
export async function captureData<T>(promise: Promise<{ status: "ok"; data: T } | { status: "error"; error: AppErrorDto }>): Promise<T> {
  const result = await promise; if (result.status === "error") throw new Error(result.error.message); return result.data;
}
export function captureError(error: unknown) { return error instanceof Error ? error.message : "接口捕获操作失败"; }
// Serialize teardown and remount (including StrictMode) before requesting another
// backend subscription. The server allows one owner and one unacknowledged notice.
let lifecycle: Promise<void> = Promise.resolve();

function serializeRelease(request: () => Promise<void>, onError: (error: unknown) => void) {
  const release = acquireWorkspaceLease("", "pending");
  lifecycle = lifecycle.then(request).catch(onError).finally(release);
}

export function watchCaptureTab(onError: (error: unknown) => void) {
  return useWorkspaceTabsStore.subscribe(({ tabPaths }, previous) => {
    if (!previous.tabPaths.includes("/api") || tabPaths.includes("/api") || !isTauri()) return;
    const id = getWindowOwnerId();
    if (id) serializeRelease(async () => { await captureData(commands.closeDetachedApiCapture(id)); }, onError);
  });
}

export function connectCapture(onNotice: (notice: CaptureNotice) => Promise<void>, onError: (error: unknown) => void) {
  let disposed = false; let session: string | undefined;
  const channel = new Channel<CaptureNotice>();
  channel.onmessage = notice => {
    void (async () => {
      if (!disposed) await onNotice(notice);
      await captureData(commands.acknowledgeApiCapture(notice.sessionId, notice.sequence));
    })().catch(error => { if (!disposed) onError(error); });
  };
  lifecycle = lifecycle.catch(() => undefined).then(async () => {
    if (!isTauri() || disposed) return;
    session = await captureData(commands.subscribeApiCapture(channel));
  }).catch(error => { if (!disposed) onError(error); });
  return () => {
    if (disposed) return;
    disposed = true;
    const retain = useWorkspaceTabsStore.getState().tabPaths.includes("/api");
    serializeRelease(async () => {
      try {
        if (!session) return;
        if (retain) await captureData(commands.detachApiCapture(session));
        else await captureData(commands.disconnectApiCapture(session));
      } finally {
        channel.onmessage = () => undefined;
      }
    }, onError);
  };
}
