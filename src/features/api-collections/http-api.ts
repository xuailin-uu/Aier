import { Channel, isTauri } from "@tauri-apps/api/core";
import { commands, type CollectionHttpNotice, type CollectionHttpState } from "../../lib/ipc/bindings";
import { collectionData } from "./api";

export const collectionHttpKey = ["collection-http", "executions"] as const;
export const collectionHttpActive = (state: CollectionHttpState) => !["completed", "failed", "cancelled"].includes(state);
export const collectionHttpLabels: Record<CollectionHttpState, string> = { preparing: "准备中", sending: "发送中", receiving: "接收中", cancelling: "取消中", completed: "已完成", failed: "请求失败", cancelled: "已取消" };
export function collectionSize(bytes: number) { return bytes >= 1048576 ? `${(bytes / 1048576).toFixed(2)} MiB` : bytes >= 1024 ? `${(bytes / 1024).toFixed(1)} KiB` : `${bytes} B`; }

// One workspace owns one acknowledged channel. StrictMode teardown must finish
// before a fresh owner can reserve requests; the backend also enforces this lease.
let lifecycle: Promise<void> = Promise.resolve();
export function connectCollectionHttp(onNotice: (notice: CollectionHttpNotice) => void, onError: (error: unknown) => void) {
  let disposed = false;
  let owner: string | undefined;
  let closeAttempt: Promise<void> | undefined;
  const channel = new Channel<CollectionHttpNotice>();
  channel.onmessage = notice => {
    if (!disposed) onNotice(notice);
    void collectionData(commands.acknowledgeApiCollectionRequests(notice.sessionId, notice.sequence)).catch(error => { if (!disposed) onError(error); });
  };
  const ready = lifecycle.catch(() => undefined).then(async () => {
    if (disposed || !isTauri()) return undefined;
    owner = await collectionData(commands.subscribeApiCollectionRequests(channel));
    return owner;
  });
  lifecycle = ready.then(() => undefined, error => { if (!disposed) onError(error); });
  return { ready, close: (barrier?: Promise<unknown>) => {
    if (closeAttempt) return closeAttempt;
    disposed = true;
    closeAttempt = lifecycle.catch(() => undefined).then(async () => {
      await barrier;
      if (owner) await collectionData(commands.disconnectApiCollectionRequests(owner));
      channel.onmessage = () => undefined;
    }).catch(error => {
      closeAttempt = undefined;
      throw error;
    });
    lifecycle = closeAttempt;
    return closeAttempt;
  } };
}
