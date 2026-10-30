import { Channel, isTauri } from "@tauri-apps/api/core";
import { commands, type AppErrorDto, type CaptureNotice } from "../../lib/ipc/bindings";
export async function captureData<T>(promise: Promise<{ status: "ok"; data: T } | { status: "error"; error: AppErrorDto }>): Promise<T> {
  const result = await promise; if (result.status === "error") throw new Error(result.error.message); return result.data;
}
export function captureError(error: unknown) { return error instanceof Error ? error.message : "接口捕获操作失败"; }
// Serialize teardown and remount (including StrictMode) before requesting another
// backend subscription. The server allows one owner and one unacknowledged notice.
let lifecycle: Promise<void> = Promise.resolve();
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
    disposed = true;
    lifecycle = lifecycle.then(async () => {
      if (session) await captureData(commands.disconnectApiCapture(session));
      channel.onmessage = () => undefined;
    }).catch(onError);
  };
}
