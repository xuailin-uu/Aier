import { useEffect, useLayoutEffect, useState, useSyncExternalStore } from "react";
import { workspaceNavigationItem, workspaceEmptyPath } from "./workspace-navigation";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";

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

const resumeKey = "toolbox:workspace-resume-v1";
export function prepareResume(path: string) {
  if (leases.size || path.startsWith("/settings")) return false;
  const { tabPaths, split } = useWorkspaceTabsStore.getState();
  if (tabPaths.length > 12) return false;
  try {
    localStorage.setItem(resumeKey, JSON.stringify({ path, tabPaths, split }));
    return true;
  } catch { return false; }
}

export function resumeWorkspace() {
  try {
    const raw = localStorage.getItem(resumeKey);
    localStorage.removeItem(resumeKey);
    if (!raw || raw.length > 2048) return workspaceEmptyPath;
    const { path, tabPaths, split } = JSON.parse(raw);
    const valid = (x: unknown): x is string => typeof x === "string" && Boolean(workspaceNavigationItem(x));
    if (!Array.isArray(tabPaths) || tabPaths.length > 12 || !tabPaths.every(valid)) return workspaceEmptyPath;
    const store = useWorkspaceTabsStore.getState();
    for (const tab of tabPaths) store.openTab(tab);
    if (split && tabPaths.includes(split.path) && (split.direction === "right" || split.direction === "down")) {
      store.splitTab(split.path, split.direction);
      if (Number.isFinite(split.ratio)) store.setSplitRatio(split.ratio);
    }
    return valid(path) || path === "/system/network" || path === "/system/environment" ? path : workspaceEmptyPath;
  } catch { return workspaceEmptyPath; }
}

export function useWindowVisibility() {
  const [visible, setVisible] = useState(() => document.visibilityState !== "hidden");
  useEffect(() => {
    const update = () => {
      if (!document.hidden) {
        try { localStorage.removeItem(resumeKey); } catch { /* storage unavailable */ }
      }
      setVisible(!document.hidden);
    };
    document.addEventListener("visibilitychange", update);
    return () => document.removeEventListener("visibilitychange", update);
  }, []);
  return visible;
}

export function useRecentPages(paths: string[], primary: string, secondary?: string) {
  const [recent, setRecent] = useState<Map<string, number>>(() => new Map());
  useEffect(() => {
    for (const path of positions.keys()) if (!paths.includes(path) && !pinned.includes(path)) positions.delete(path);
    setRecent(last => {
      const next = new Map([...last].filter(([path]) => paths.includes(path)));
      for (const path of [primary, secondary]) if (path && paths.includes(path)) {
        next.delete(path);
        next.set(path, Date.now() + 60_000);
      }
      return new Map([...next].slice(-2));
    });
  }, [paths, primary, secondary]);
  useEffect(() => {
    if (!recent.size) return;
    const timer = setTimeout(() => setRecent(old => new Map([...old].filter(([, until]) => until > Date.now()))),
      Math.max(0, Math.min(...recent.values()) - Date.now()));
    return () => clearTimeout(timer);
  }, [recent]);
  return recent;
}
