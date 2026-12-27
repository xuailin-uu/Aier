import { Channel, isTauri } from "@tauri-apps/api/core";
import { commands, type DatabaseFilePosition, type DatabaseFileTaskFrame, type DatabaseViewHandoff } from "../../lib/ipc/bindings";
import { acquireWorkspaceLease, readPageMetadata } from "../../lib/workspace-resources";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { databaseData, databaseError, databaseErrorCode } from "./api";

type Failure = (message: string, code: string | null) => void;
let lifecycle = Promise.resolve();

function transition(request: () => Promise<void>, onError: Failure) {
  const release = acquireWorkspaceLease("", "pending");
  lifecycle = lifecycle.then(request).catch(error => onError(databaseError(error), databaseErrorCode(error))).finally(release);
}

// Only the original picker owns a start request. Reopening the view can only
// replace its progress subscription, including when a terminal event raced it.
export function observeFileTask(
  taskId: string,
  initial: Channel<DatabaseFileTaskFrame> | null,
  receive: (frame: DatabaseFileTaskFrame) => void,
  onError: Failure,
) {
  const subscriptionId = initial ? taskId : crypto.randomUUID();
  const channel = initial ?? new Channel<DatabaseFileTaskFrame>();
  let attached = !!initial;
  let disposed = false;
  let sequence = -1;
  let complete = false;
  function deliver(frame: DatabaseFileTaskFrame) {
    if (disposed || complete || frame.taskId !== taskId || frame.sequence <= sequence) return;
    sequence = frame.sequence;
    complete = frame.terminal;
    receive(frame);
  }
  channel.onmessage = deliver;
  if (!initial) {
    transition(async () => {
      if (disposed) return;
      const latest = await databaseData(commands.resumeDatabaseFileTask(taskId, subscriptionId, channel));
      attached = true;
      if (latest) deliver(latest);
    }, (message, code) => { if (!disposed) onError(message, code); });
  }
  return () => {
    if (disposed) return;
    disposed = true;
    channel.onmessage = () => undefined;
    transition(async () => {
      if (attached && !complete) await databaseData(commands.detachDatabaseFileTask(taskId, subscriptionId));
    }, onError);
  };
}

// Closing a tab must await the host's terminal state, even when the progress
// viewer is detached. A repeated close after confirmation is a no-op.
const released = new WeakSet<DatabaseFilePosition>();
export function activeFilePosition() {
  const file = readPageMetadata<DatabaseViewHandoff | null>("/database", "position", null)?.file;
  return file && !file.notified && !released.has(file) ? file : null;
}

export async function cancelFilePosition(file: DatabaseFilePosition) {
  if (file.notified || released.has(file)) return;
  try {
    await databaseData(commands.cancelDatabaseFileTask(file.taskId));
  } catch (error) {
    if (databaseErrorCode(error) !== "database.not_found") throw error;
  }
  released.add(file);
}

export function watchDatabaseTab(onError: Failure) {
  return useWorkspaceTabsStore.subscribe(({ tabPaths }, previous) => {
    if (!previous.tabPaths.includes("/database") || tabPaths.includes("/database") || !isTauri()) return;
    const file = activeFilePosition();
    if (file) transition(() => cancelFilePosition(file), onError);
  });
}
