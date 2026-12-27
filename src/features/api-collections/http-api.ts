import { Channel, isTauri } from "@tauri-apps/api/core";
import { commands, type CollectionHttpNotice, type CollectionHttpState, type CollectionViewPosition } from "../../lib/ipc/bindings";
import { collectionData } from "./api";
import { collectionTransition, shareLastDisconnect } from "./observer";

export const collectionHttpKey = ["collection-http", "executions"] as const;
export const collectionHttpActive = (state: CollectionHttpState) => !["completed", "failed", "cancelled"].includes(state);
export const collectionHttpLabels: Record<CollectionHttpState, string> = { preparing: "准备中", sending: "发送中", receiving: "接收中", cancelling: "取消中", completed: "已完成", failed: "请求失败", cancelled: "已取消" };
export function collectionSize(bytes: number) { return bytes >= 1048576 ? `${(bytes / 1048576).toFixed(2)} MiB` : bytes >= 1024 ? `${(bytes / 1024).toFixed(1)} KiB` : `${bytes} B`; }

// One workspace owns one acknowledged channel. StrictMode teardown must finish
// before a fresh owner can reserve requests; the backend also enforces this lease.
export function connectCollectionHttp(onNotice: (notice: CollectionHttpNotice) => void, onError: (error: unknown) => void, resume?: CollectionViewPosition | null) {
  let disposed = false;
  let owner: string | undefined;
  let observer: string | undefined;
  let closeAttempt: Promise<void> | undefined;
  const channel = new Channel<CollectionHttpNotice>();
  channel.onmessage = notice => {
    if (observer && observer !== notice.sessionId) return;
    if (!disposed) onNotice(notice);
    void collectionData(commands.acknowledgeApiCollectionRequests(notice.sessionId, notice.sequence)).catch(error => { if (!disposed) onError(error); });
  };
  const ready = collectionTransition(async () => {
    if (disposed || !isTauri()) return undefined;
    if (resume) {
      observer = crypto.randomUUID();
      await collectionData(commands.resumeCollectionObserver(resume.ownerId, resume.observerId, observer, channel));
      owner = resume.ownerId;
    } else {
      owner = await collectionData(commands.subscribeApiCollectionRequests(channel));
      observer = owner;
    }
    return owner;
  });
  void ready.catch(error => { if (!disposed) onError(error); });
  return { ready, observer: () => observer, close: (barrier?: Promise<unknown>, detach = false) => {
    if (closeAttempt) return closeAttempt;
    disposed = true;
    closeAttempt = collectionTransition(async () => {
      await barrier;
      if (owner && observer) {
        if (detach) await collectionData(commands.detachCollectionObserver(owner, observer));
        else await shareLastDisconnect(observer);
      }
      channel.onmessage = () => undefined;
    }).catch(error => {
      closeAttempt = undefined;
      throw error;
    });
    return closeAttempt;
  } };
}
