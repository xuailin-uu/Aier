import {
  createContext, useContext, useLayoutEffect, useRef, useState, useSyncExternalStore, type RefObject,
} from "react";
import { useWorkspaceTabsStore, type WorkspacePane } from "../stores/workspace-tabs-store";
import {
  isSettingsPath, type SettingsPath, workspaceEmptyPath, workspaceNavigationItem, workspaceTabPath,
} from "./workspace-navigation";
import type { CloudHandoff, PlannerEditHandoff, PlannerHandoff } from "./ipc/bindings";
import { createWorkspaceHandoff } from "./workspace-handoff";
import { createResumeTransaction, getStoredHandoff } from "./workspace-resume";

export type { SettingsPath } from "./workspace-navigation";
export type SettingsResidency = "clean" | "dirty" | "pending" | "authorizing" | "selecting";
type LeaseKind = "consumer" | "dirty" | "pending";
type Page = { path: string; pane: WorkspacePane | "settings" | "retained" };

export const WorkspacePaneContext = createContext<Page | null>(null);
export function useWorkspaceVisible() {
  return useContext(WorkspacePaneContext)?.pane !== "retained";
}

const views = new Map<symbol, Page>();
const settings = new Map<symbol, { path: SettingsPath; state: SettingsResidency; unsaved: boolean }>();
const edited = new Set<SettingsPath>();
const leases = new Map<symbol, { path: string; kind: LeaseKind }>();
const listeners = new Set<() => void>();
let currentPath = "";
let lastSettingsPath: SettingsPath | null = null;
let notifying = false;

// A single commit may first clean up old effects and then attach new ones. A
// transient zero between them must never turn into a host hibernation permit.
function changed() {
  if (notifying || (!listeners.size && !edited.size)) return;
  notifying = true;
  queueMicrotask(() => {
    notifying = false;
    for (const path of edited) if (!settingsBlocker(path)) edited.delete(path);
    listeners.forEach(listener => listener());
  });
}

export function subscribeWorkspaceResources(listener: () => void) {
  listeners.add(listener);
  const unsubscribe = useWorkspaceTabsStore.subscribe(changed);
  return () => { unsubscribe(); listeners.delete(listener); };
}

export function useWorkspaceLocation(path: string) {
  useLayoutEffect(() => {
    if (lastSettingsPath && lastSettingsPath !== path) positions.delete(lastSettingsPath);
    lastSettingsPath = isSettingsPath(path) ? path : null;
    currentPath = path;
    changed();
    return () => { currentPath = ""; changed(); };
  }, [path]);
}

// Only committed routes register, below their Suspense fallback. The system
// shell itself is not a business view. Each real child owns its own entry.
export function useWorkspaceView(path: string) {
  const pane = useContext(WorkspacePaneContext)?.pane ?? "primary";
  useLayoutEffect(() => {
    const owner = Symbol();
    views.set(owner, { path, pane });
    changed();
    return () => { views.delete(owner); changed(); };
  }, [path, pane]);
}

export function useSettingsPath(fallback: SettingsPath) {
  const page = useContext(WorkspacePaneContext);
  return page && isSettingsPath(page.path) ? page.path : fallback;
}

export function useSettingsResidency(path: SettingsPath, state: SettingsResidency | null, unsaved = false) {
  useLayoutEffect(() => {
    if (state === null) return;
    const owner = Symbol();
    settings.set(owner, { path, state, unsaved });
    changed();
    return () => { settings.delete(owner); changed(); };
  }, [path, state, unsaved]);
}

export function settingsBlocker(path: string): Exclude<SettingsResidency, "clean"> | null {
  if (!isSettingsPath(path)) return null;
  let dirty = false;
  for (const entry of settings.values()) {
    if (entry.path !== path || entry.state === "clean") continue;
    if (entry.state !== "dirty") return entry.state;
    dirty = true;
  }
  for (const lease of leases.values()) {
    if (lease.path === path && lease.kind === "pending") return "pending";
  }
  return dirty ? "dirty" : null;
}

// Merely opening an editor protects hibernation, but does not require a
// discard prompt at application exit. Input events also bubble from portals.
export function recordSettingsInput(path: string) {
  if (isSettingsPath(path) && settingsBlocker(path) === "dirty") edited.add(path);
}

export function settingsExitBlocker(path: string) {
  if (!isSettingsPath(path)) return null;
  const state = settingsBlocker(path);
  if (state === "pending" || state === "authorizing" ||
    [...leases.values()].some(item => item.path === path && item.kind === "pending")) return "pending";
  if (state === "dirty" && (edited.has(path) ||
    [...settings.values()].some(item => item.path === path && item.unsaved))) return "dirty";
  return null;
}

function settingsBlocked(path: string) {
  if (!path.startsWith("/settings")) return false;
  return !isSettingsPath(path) || settingsBlocker(path) !== null ||
    ![...settings.values()].some(entry => entry.path === path);
}

// Keep one clean registration in the settings shell after removing its child.
// Acquiring it first prevents a hidden page from alternately mounting and
// unregistering. Releasing it on return requires a fresh child registration.
export function useDetachedSettings(path: string) {
  const visible = useWorkspaceVisible();
  const [detached, setDetached] = useState<string | null>(null);
  useLayoutEffect(() => {
    if (visible || !isSettingsPath(path)) {
      setDetached(null);
      return;
    }
    const owner = Symbol();
    const detach = () => {
      if (settings.has(owner) || settingsBlocked(path) ||
        [...leases.values()].some(entry => entry.path === path || !entry.path)) return;
      settings.set(owner, { path, state: "clean", unsaved: false });
      setDetached(path);
    };
    const stop = subscribeWorkspaceResources(detach);
    detach();
    return () => { stop(); settings.delete(owner); changed(); };
  }, [path, visible]);
  return !visible && detached === path;
}

export function getWorkspaceResourceCounts() {
  const counts = {
    activeViews: 0, retainedViews: 0, emptyContainers: 0,
    consumers: 0, dirty: 0, pending: 0, settingsBlocked: Number(settingsBlocked(currentPath)),
  };
  for (const { path, pane } of views.values()) {
    if (path === workspaceEmptyPath) counts.emptyContainers++;
    else if (pane === "retained") counts.retainedViews++;
    else counts.activeViews++;
  }
  for (const { kind } of leases.values()) {
    if (kind === "consumer") counts.consumers++;
    else counts[kind]++;
  }
  for (const { state } of settings.values()) {
    if (state === "dirty") counts.dirty++;
    else if (state !== "clean") counts.pending++;
  }
  return counts;
}

// A transferable editor remains mounted while the process accepts its
// exact draft. This pin does not grant hibernation. Rust also requires zero
// mounted views and a second read of the current generation before release.
const transferring = new Map<symbol, PlannerEditHandoff>();
let accepted: PlannerEditHandoff | null = null;
let recovering: PlannerEditHandoff | null = null;
let finishWake = false;
const mountedRecoveries = new Map<symbol, PlannerEditHandoff>();

export function useScheduleHandoff(draft: PlannerEditHandoff | null, recovered: PlannerEditHandoff | null) {
  useLayoutEffect(() => {
    if (!draft?.unsaved) return;
    const owner = Symbol();
    transferring.set(owner, draft);
    publishLeases();
    return () => { transferring.delete(owner); publishLeases(); };
  }, [draft]);
  useLayoutEffect(() => {
    if (!recovered?.unsaved) return;
    const owner = Symbol();
    mountedRecoveries.set(owner, recovered);
    changed();
    return () => { mountedRecoveries.delete(owner); changed(); };
  }, [recovered]);
}

export function hasUnregisteredScheduleDraft() {
  const pending = recovering ?? accepted;
  return !!pending && ![...mountedRecoveries.values()].includes(pending) &&
    ![...transferring.values()].includes(pending);
}

let pinned: readonly string[] = [];
const pinListeners = new Set<() => void>();
function publishLeases() {
  const paths = [...new Set(Array.from(leases.values(), lease => lease.path))]
    .filter(path => workspaceNavigationItem(workspaceTabPath(path)));
  if (!paths.includes("/schedule") && [...transferring.values()].some(item => item !== accepted)) {
    paths.push("/schedule");
  }
  if (paths.length !== pinned.length || paths.some(path => !pinned.includes(path))) {
    pinned = paths;
    pinListeners.forEach(listener => listener());
  }
  changed();
}
function subscribePins(listener: () => void) {
  pinListeners.add(listener);
  return () => { pinListeners.delete(listener); };
}

export function useWorkspaceLeases() {
  return useSyncExternalStore(subscribePins, () => pinned, () => pinned);
}

export function hasWorkspaceDraft(path: string) {
  for (const lease of leases.values()) {
    if (lease.path === path && lease.kind === "dirty") return true;
  }
  return false;
}

export function acquireWorkspaceLease(path: string, kind: LeaseKind) {
  const owner = Symbol();
  leases.set(owner, { path, kind });
  publishLeases();
  return () => { if (leases.delete(owner)) publishLeases(); };
}

// Dialogs can close before their commands settle. Retain the transaction
// independently of the component cleanup, including failure and cancellation.
export async function runWorkspaceOperation<T>(path: string, action: () => Promise<T>) {
  const release = acquireWorkspaceLease(path, "pending");
  try { return await action(); }
  finally { release(); }
}

function useOwnerPath(path: string) {
  const page = useContext(WorkspacePaneContext);
  return page && workspaceTabPath(page.path) === workspaceTabPath(path) ? page.path : path;
}

// An existing consumer keeps its original lifetime. A second owner on the
// same route cannot be released by the first owner's late cleanup.
export function useWorkspaceLease(path: string, required: boolean, kind: LeaseKind = "consumer") {
  const ownerPath = useOwnerPath(path);
  useLayoutEffect(() => {
    if (required) return acquireWorkspaceLease(ownerPath, kind);
  }, [ownerPath, required, kind]);
}

// Undo/search state and open panels belong to the tab. Unlike an unfinished
// operation, they cannot keep their own closed tab mounted indefinitely.
export function useWorkspaceTabLease(path: string, required: boolean, kind: "consumer" | "dirty" = "consumer") {
  const tab = workspaceTabPath(path);
  const open = useWorkspaceTabsStore(state => state.tabPaths.includes(tab));
  useWorkspaceLease(path, open && required, kind);
}

// Guard callbacks can inspect editor refs that change independently of React.
// Re-read them before minimizing or accepting a new resume snapshot.
const guards = new Set<() => void>();
export function refreshWorkspaceGuards() {
  guards.forEach(refresh => refresh());
}

export function useWorkspaceGuard(path: string, blocked: () => boolean) {
  const ownerPath = useOwnerPath(path);
  const read = useRef(blocked);
  const update = useRef<() => void>(() => {});
  useLayoutEffect(() => {
    let release: (() => void) | undefined;
    const refresh = () => {
      if (read.current()) release ??= acquireWorkspaceLease(ownerPath, "dirty");
      else { release?.(); release = undefined; }
    };
    update.current = refresh;
    guards.add(refresh);
    return () => { guards.delete(refresh); release?.(); };
  }, [ownerPath]);
  useLayoutEffect(() => { read.current = blocked; update.current(); });
}

// Composition events also bubble through React portals. Retain the actual
// editing pane until its final input event can commit the draft.
export function useCompositionLease() {
  const composing = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => () => { composing.current?.(); }, []);
  return {
    start(path: string) {
      const previous = composing.current;
      composing.current = acquireWorkspaceLease(path, "pending");
      previous?.();
    },
    end() {
      const release = composing.current;
      composing.current = undefined;
      if (release) queueMicrotask(release);
    },
  };
}

let nativeVisible = true;
const visibilityListeners = new Set<() => void>();
export function windowVisible() {
  return nativeVisible && (typeof document === "undefined" || (document.visibilityState !== "hidden" && !document.hidden));
}
function updateVisibility() {
  refreshWorkspaceGuards();
  visibilityListeners.forEach(listener => listener());
  changed();
}
export function setNativeWindowVisible(visible: boolean) {
  if (visible === nativeVisible) return;
  nativeVisible = visible;
  updateVisibility();
}
export function subscribeVisibility(listener: () => void) {
  if (!visibilityListeners.size) document.addEventListener("visibilitychange", updateVisibility);
  visibilityListeners.add(listener);
  return () => {
    visibilityListeners.delete(listener);
    if (!visibilityListeners.size) document.removeEventListener("visibilitychange", updateVisibility);
  };
}
export function useWindowVisibility() {
  return useSyncExternalStore(subscribeVisibility, windowVisible, windowVisible);
}

export function useWorkspaceActivity() {
  const visible = useWindowVisibility();
  return useWorkspaceVisible() && visible;
}

// Only lightweight, per-tab UI state lives here. Keys are defined by the
// mounted pages. The resume validator only selects whitelisted metadata.
const positions = new Map<string, Map<string, unknown>>();
function remember(path: string, key: string, value: unknown) {
  const page = positions.get(path) ?? new Map<string, unknown>();
  if (handoff.preparing && !Object.is(page.get(key), value)) changed();
  page.set(key, value);
  positions.set(path, page);
}

export function usePageMetadata<T>(path: string, key: string, value: T) {
  useLayoutEffect(() => { remember(path, key, value); }, [path, key, value]);
}

export function readPageMetadata<T>(path: string, key: string, initial: T) {
  return positions.get(path)?.has(key) ? positions.get(path)?.get(key) as T : initial;
}

export function usePageValue<T>(path: string, key: string, initial: T) {
  const [value, set] = useState<T>(() => readPageMetadata(path, key, initial));
  usePageMetadata(path, key, value);
  return [value, set] as const;
}

// A scroll event should never force a React render. While a lazy child loads,
// ignore the temporary zero from its placeholder, and stop restoring once the
// requested offset is reachable or the user takes control.
export function usePageScroll(
  path: string, key: string, ref: RefObject<HTMLElement | null>, ready = true,
) {
  const visible = useWorkspaceVisible();
  useLayoutEffect(() => {
    const el = ref.current;
    if (!visible || !ready || !el) return;
    const target = readPageMetadata(path, key, 0);
    let restoring = true;
    const observer = new ResizeObserver(() => restore());
    function stop() {
      restoring = false;
      observer.disconnect();
    }
    function restore() {
      if (!restoring || !el) return;
      el.scrollTop = target;
      if (el.scrollTop >= target || el.scrollHeight - el.clientHeight >= target) stop();
    }
    function save() {
      if (!restoring && el) remember(path, key, Math.max(0, el.scrollTop));
    }
    if (el.firstElementChild) observer.observe(el.firstElementChild);
    observer.observe(el);
    restore();
    el.addEventListener("scroll", save, { passive: true });
    el.addEventListener("wheel", stop, { passive: true });
    el.addEventListener("pointerdown", stop);
    el.addEventListener("keydown", stop);
    return () => {
      stop();
      el.removeEventListener("scroll", save);
      el.removeEventListener("wheel", stop);
      el.removeEventListener("pointerdown", stop);
      el.removeEventListener("keydown", stop);
    };
  }, [path, key, ref, visible, ready]);
}

export function useReleaseClosedPositions(paths: readonly string[]) {
  useLayoutEffect(() => {
    for (const path of positions.keys()) {
      if (!isSettingsPath(path) && !paths.includes(workspaceTabPath(path))) positions.delete(path);
    }
  }, [paths]);
}

const handoff = createWorkspaceHandoff(positions, changed);
export const getHostedSettingsOperations = handoff.operations;
export const rememberHostedSettingsOperation = handoff.rememberOperation;
export const forgetHostedSettingsOperation = handoff.forgetOperation;

const resume = createResumeTransaction((path, pane) =>
  [...views.values()].some(view => view.path === path && view.pane === pane), positions);

let unresolved: string | null = null;
export const unreadWorkspaceGeneration = () => unresolved;
// A fresh process can restore the layout and re-read a saved cloud document.
// Never persist tray handoffs, unsubmitted edits, commands or session handles.
export function prepareUpdateResume(path: string) {
  const snapshot = createResumeTransaction(() => false, positions);
  const cloud = readPageMetadata<CloudHandoff | null>("/files/drafts", "position", null);
  const doc = cloud?.document;
  const reference = cloud?.libraryId && doc && useWorkspaceTabsStore.getState().tabPaths.includes("/files/drafts")
    ? { libraryId: cloud.libraryId, id: doc.id, revision: doc.revision, waitingForSync: doc.waitingForSync } : undefined;
  if (!snapshot.prepare(path, undefined, undefined, reference) && (!reference || !snapshot.prepare(path))) {
    return null;
  }
  return snapshot.cancel;
}

export function prepareResume(path: string, generation?: string, id?: string) {
  if (unresolved || recovering) return false;
  refreshWorkspaceGuards();
  const { consumers, dirty, pending } = getWorkspaceResourceCounts();
  if (consumers || dirty || pending || settingsBlocked(path)) return false;
  if (currentPath && currentPath !== path) return false;
  const { tabPaths, split } = useWorkspaceTabsStore.getState();
  const draft = readPageMetadata<PlannerHandoff | null>("/schedule", "position", null)?.edit;
  if ([...transferring.values()].some(current => current !== draft)) return false;
  if (draft?.unsaved && (!generation || !id || !tabPaths.includes("/schedule") ||
    (path !== "/schedule" && (isSettingsPath(path) || split?.path !== "/schedule")))) return false;
  const token = generation && id ? handoff.prepare(tabPaths, generation, id) : undefined;
  if (token === null || !resume.prepare(path, generation, token)) return false;
  if (draft?.unsaved && token && draft !== accepted) {
    accepted = draft;
    publishLeases();
  }
  return true;
}

export async function loadWorkspaceHandoff(generation?: string, draftPending = false) {
  if (!generation) return !unresolved;
  const stored = getStoredHandoff(generation);
  if (!stored && !draftPending) return !unresolved;
  unresolved = generation;
  if (!stored) return false;
  if (!await handoff.load(generation, stored.token, stored.paths)) return false;
  if (unresolved !== generation || getStoredHandoff(generation)?.token !== stored.token) return false;
  const draft = readPageMetadata<PlannerHandoff | null>("/schedule", "position", null)?.edit;
  recovering = draft?.unsaved ? draft : null;
  unresolved = null;
  return true;
}
export function resumeWorkspace(generation?: string) {
  return unresolved ? "/overview" : resume.restore(generation, handoff.matches);
}
export function confirmWorkspaceResume() {
  if (!isWorkspaceResumeReady() || !resume.confirm()) return false;
  recovering = null;
  if (finishWake) {
    finishWake = false;
    resume.cancel();
    handoff.cancel();
  }
  handoff.confirm();
  return true;
}
export function cancelWorkspaceResume() {
  if (accepted && ![...transferring.values()].includes(accepted)) {
    recovering = accepted;
    finishWake = true;
  }
  accepted = null;
  if (finishWake) return;
  resume.cancel();
  handoff.cancel();
}
export function isWorkspaceResumeReady() {
  return !unresolved && resume.ready() && (!recovering || [...mountedRecoveries.values()].includes(recovering));
}
export const getWorkspaceResumeGeneration = resume.generation;
