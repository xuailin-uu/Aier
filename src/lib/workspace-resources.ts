import { useLayoutEffect, useState, useSyncExternalStore } from "react";

const listeners = new Set<() => void>();
const leases = new Map<symbol, string>();
let pinned: readonly string[] = [];
function publish() {
  pinned = [...new Set(leases.values())];
  listeners.forEach(listener => listener());
}
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

// A lease keeps a live consumer (PTY, uncommitted session, editor) attached.
// It stores no data from that consumer and ends as soon as ownership ends.
export function useWorkspaceLease(path: string, required: boolean) {
  useLayoutEffect(() => {
    if (!required) return;
    const owner = Symbol(path);
    leases.set(owner, path);
    publish();
    return () => { leases.delete(owner); publish(); };
  }, [path, required]);
}
export function useWorkspaceLeases() {
  return useSyncExternalStore(subscribe, () => pinned);
}

const positions = new Map<string, Map<string, unknown>>();
export function usePageValue<T>(path: string, key: string, initial: T) {
  const [value, set] = useState<T>(() => positions.get(path)?.has(key) ? positions.get(path)?.get(key) as T : initial);
  useLayoutEffect(() => {
    const page = positions.get(path) ?? new Map<string, unknown>();
    if ((JSON.stringify(value)?.length ?? Infinity) < 2048) page.set(key, value);
    else page.delete(key);
    positions.set(path, page);
  }, [path, key, value]);
  return [value, set] as const;
}
