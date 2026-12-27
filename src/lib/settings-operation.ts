import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import {
  commands, type SettingsOperationKey, type SettingsOperationKind, type SettingsOperationPosition,
  type SettingsOperationRequest, type SettingsOperationSnapshot,
} from "./ipc/bindings";
import {
  acquireWorkspaceLease, forgetHostedSettingsOperation, getHostedSettingsOperations,
  rememberHostedSettingsOperation, subscribeWorkspaceResources, useWorkspaceActivity, useWorkspaceLease,
  type SettingsPath,
} from "./workspace-resources";

type Outcome = (value: SettingsOperationSnapshot, owner: SettingsOperationPosition) => void;
const starting = new Set<SettingsOperationKind>();

function current(key: SettingsOperationKey) {
  return getHostedSettingsOperations().find(item => item.key.id === key.id && item.key.token === key.token);
}
function terminal(value: SettingsOperationSnapshot) {
  return value.status !== "running" && value.status !== "cancelling";
}

// Full reports arrive on attachment, a revision gap and terminal completion.
// Keep only this consumer's bounded metadata list between incremental frames.
function receivedFrame(previous: SettingsOperationSnapshot | null, frame: SettingsOperationSnapshot): SettingsOperationSnapshot {
  if (frame.result || frame.progress?.kind !== "upload") return frame;
  const progress = frame.progress.value;
  const items = previous?.result?.kind === "cloudUpload" ? previous.result.value?.items ?? [] : [];
  const item = progress.item;
  if (item && item.index !== items.length) throw new Error("missing upload progress");
  return { ...frame, result: { kind: "cloudUpload", value: { progress, items: item ? [...items, item] : items } } };
}

async function release(owner: SettingsOperationPosition, value: SettingsOperationSnapshot) {
  if (!current(owner.key) || !terminal(value)) return false;
  const result = await commands.releaseSettingsOperation(owner.key, value.revision);
  if (result.status === "error") { toast.error(result.error.message); return false; }
  if (result.data) forgetHostedSettingsOperation(owner);
  return result.data;
}

// Mounting, becoming visible and receiving a progress update are strictly
// read-only. Only an explicit caller of start() can submit an action.
export function useSettingsOperation(
  path: SettingsPath | "/files/drafts",
  kinds: readonly SettingsOperationKind[],
  complete: Outcome,
) {
  const visible = useWorkspaceActivity();
  const records = useSyncExternalStore(subscribeWorkspaceResources, getHostedSettingsOperations, getHostedSettingsOperations);
  const entry = records.find(item => kinds.includes(item.kind));
  const key = entry?.key;
  const [received, setReceived] = useState<{ id: string; value: SettingsOperationSnapshot } | null>(null);
  const [startingHere, setStarting] = useState(false);
  const [unread, setUnread] = useState<string | null>(null);
  const [reconnect, retry] = useState(0);
  const latest = useRef(complete);
  useEffect(() => { latest.current = complete; });
  const value = key && received?.id === key.id ? received.value : null;
  const failedRead = !!key && unread === key.id;
  useWorkspaceLease(path, failedRead);
  useEffect(() => {
    if (!key || !visible) { setReceived(null); return; }
    let stopped = false;
    async function observe(owner: SettingsOperationKey) {
      let after: number | null = null;
      let prior: SettingsOperationSnapshot | null = null;
      while (!stopped && current(owner)) {
        const result = await commands.readSettingsOperation(owner, after);
        const active = current(owner);
        if (stopped || !active) return;
        if (result.status === "error") {
          if (result.error.code === "settings.operation_detached") return;
          if (result.error.code === "settings.operation_stale") {
            forgetHostedSettingsOperation(active);
            toast.error(result.error.message);
            return;
          }
          throw result.error;
        }
        const snapshot = receivedFrame(prior, result.data);
        prior = snapshot.progress?.kind === "upload" ? snapshot : null;
        if (snapshot.revision === after || (snapshot.result && snapshot.result.kind !== active.kind)) {
          throw new Error("invalid operation update");
        }
        setUnread(null);
        setReceived({ id: owner.id, value: snapshot });
        if (terminal(snapshot)) {
          if (!active.notified) {
            rememberHostedSettingsOperation({ ...active, notified: true });
            latest.current(snapshot, active);
          }
          return;
        }
        after = snapshot.revision;
      }
    }
    queueMicrotask(() => {
      void observe(key).catch(() => {
        if (stopped || !current(key)) return;
        setUnread(key.id);
        toast.error("暂时无法读取操作进度，重新打开页面后将只读取结果", {
          action: { label: "重试读取", onClick: () => retry(previous => previous + 1) },
        });
      });
    });
    return () => { stopped = true; };
  }, [key, visible, reconnect]);

  async function start(request: SettingsOperationRequest, subject: string | null = null) {
    if (!kinds.includes(request.kind) || kinds.some(kind => starting.has(kind))) return false;
    const existing = getHostedSettingsOperations().find(item => kinds.includes(item.kind));
    if (existing && (!value || !terminal(value) || key?.id !== existing.key.id)) {
      if (failedRead) retry(previous => previous + 1);
      return false;
    }
    const guard = acquireWorkspaceLease(path, "pending");
    starting.add(request.kind);
    setStarting(true);
    const identity: SettingsOperationKey = { id: crypto.randomUUID(), token: crypto.randomUUID() };
    try {
      if (existing && value && !await release(existing, value)) return false;
      const target = request.kind === "searchTest" ? { kind: "search", value: request.request.provider } as const :
        request.kind === "translationTest" ? { kind: "translation", value: request.request.provider } as const :
          request.kind === "vectorTest" ? { kind: "vector", value: request.request.connection.type } as const : null;
      const position = { key: identity, kind: request.kind, target, subject, open: true, notified: false };
      const result = await commands.startSettingsOperation(identity, request).catch(async () => {
        // A lost admission response is ambiguous. If even the lookup fails,
        // keep the only key able to recover this action and keep its consumer.
        const status = await commands.readSettingsOperation(identity, null).catch(() => null);
        if (!status || (status.status === "error" && status.error.code !== "settings.operation_stale")) {
          rememberHostedSettingsOperation(position);
          setUnread(identity.id);
          return null;
        }
        return status;
      });
      if (!result) return false;
      if (result.status === "error") {
        toast.error(result.error.message);
        return false;
      }
      rememberHostedSettingsOperation(position);
      return true;
    } catch {
      toast.error("无法确认操作状态，请核对实际结果");
      return false;
    } finally {
      starting.delete(request.kind);
      setStarting(false);
      guard();
    }
  }

  function setOpen(open: boolean) {
    const latest = key && current(key);
    if (latest) rememberHostedSettingsOperation({ ...latest, open });
  }

  async function cancel() {
    if (!key || !current(key) || (value && terminal(value))) return;
    try {
      const result = await commands.cancelSettingsOperation(key);
      if (result.status === "error") toast.error(result.error.message);
      retry(previous => previous + 1);
    } catch { toast.error("未能确认取消操作，请重新读取进度"); }
  }

  return {
    start, setOpen, cancel, entry, value,
    pending: startingHere || (!!entry && (value ? !terminal(value) : !entry.notified)),
    cancelling: value?.status === "cancelling",
    reconnect: () => retry(previous => previous + 1),
    async release() {
      try { return !!entry && !!value && await release(entry, value); }
      catch { toast.error("未能确认操作结果，请重新读取"); return false; }
    },
  };
}
