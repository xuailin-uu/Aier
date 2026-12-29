import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useLocation } from "react-router-dom";
import {
  acquireWorkspaceLease, prepareUpdateResume, hasUnregisteredScheduleDraft, isWorkspaceResumeReady, readPageMetadata, refreshWorkspaceGuards, settingsBlocker, settingsExitBlocker, unreadWorkspaceGeneration, useWorkspaceGuard, useWorkspaceLocation,
} from "../../lib/workspace-resources";
import { useWindowResidency } from "../../lib/window-residency";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "sonner";
import { commands, type CaptureViewHandoff, type DatabaseViewHandoff, type PlannerEditHandoff, type PlannerHandoff } from "../../lib/ipc/bindings";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { createWindowCloseGuardLifecycle } from "../../lib/window-close-guard";

import { workspaceTabPath } from "../../lib/workspace-navigation";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";

type ProtectionReason = "navigate" | "close";
type Protection = { description: string; discard: () => void | Promise<void>; save?: () => Promise<void>; preserveOnNavigate?: boolean; collectionObserver?: string; databaseFileId?: string; preserveOnHibernate?: PlannerEditHandoff | null; recovered?: PlannerEditHandoff | null };
// Only work attached to its matching open tab may survive hibernation.
// prepareResume still requires a generation-specific receipt. Explicit close
// and navigation keep their own confirmation rules.
export function blocksWorkspaceAction(path: string, protection: Protection | null, reason: ProtectionReason | "hibernate") {
  if (!protection) return false;
  if (reason === "navigate") return !protection.preserveOnNavigate;
  if (path === "/database" && protection.databaseFileId && reason === "hibernate") {
    const task = readPageMetadata<DatabaseViewHandoff | null>(path, "position", null)?.file;
    return !useWorkspaceTabsStore.getState().tabPaths.includes(path) || task?.taskId !== protection.databaseFileId;
  }
  if (path === "/api" && protection.collectionObserver && reason === "hibernate") {
    const view = readPageMetadata<CaptureViewHandoff | null>("/api", "position", null)?.collections;
    return !useWorkspaceTabsStore.getState().tabPaths.includes(path) || view?.observerId !== protection.collectionObserver;
  }
  if (reason !== "hibernate" || path !== "/schedule" || !protection.preserveOnHibernate) return true;
  const saved = readPageMetadata<PlannerHandoff | null>(path, "position", null);
  return !useWorkspaceTabsStore.getState().tabPaths.includes(path) || saved?.edit !== protection.preserveOnHibernate;
}
type Entry = { owner: symbol; current: () => Protection | null };
type Pending = { descriptions: string[]; discard: Array<() => void | Promise<void>>; action: () => void | Promise<void>; resolve: (allowed: boolean) => void };
type Context = {
  register: (path: string, current: () => Protection | null) => () => void;
  wouldBlock: (paths: readonly string[], reason?: ProtectionReason) => boolean;
  request: (paths: readonly string[], action: () => void | Promise<void>, reason?: ProtectionReason) => Promise<boolean>;
  paths: () => string[];
  closeReady: boolean;
  busy: () => boolean;
};
const context = createContext<Context | null>(null);
const message = (error: unknown) => error && typeof error === "object" && "message" in error && typeof error.message === "string" ? error.message : "未能完成离开保护，请重试。";
function data<T>(result: {status:"ok";data:T}|{status:"error";error:unknown}): T { if (result.status === "error") throw result.error; return result.data; }

const attachWindowCloseGuard = createWindowCloseGuardLifecycle({
  listen: (close) => getCurrentWindow().onCloseRequested(async (event) => {
    event.preventDefault();
    await close();
  }),
  register: async () => data(await commands.registerWindowCloseGuard()),
  release: async (token) => { data(await commands.releaseWindowCloseGuard(token)); },
});

export function WorkspaceProtectionProvider({children}: {children:ReactNode}) {
  const {pathname} = useLocation();
  const pathRef = useRef(pathname);
  useWorkspaceLocation(pathname);
  useLayoutEffect(() => { pathRef.current = pathname; }, [pathname]);
  const entries = useRef(new Map<string, Map<symbol, Entry>>());
  const prompt = useRef<Pending | null>(null);
  const requesting = useRef(false);
  const updating = useRef(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const isRequesting = useCallback(() => requesting.current, []);
  const [closeReady, setCloseReady] = useState(!isTauri());
  const register = useCallback((path: string, current: () => Protection | null) => {
    const owner = Symbol(path);
    const group = entries.current.get(path) ?? new Map<symbol, Entry>();
    group.set(owner, { owner, current }); entries.current.set(path, group);
    return () => { const group = entries.current.get(path); group?.delete(owner); if (group?.size === 0) entries.current.delete(path); };
  },[]);
  useLayoutEffect(() => {
    if (!unreadWorkspaceGeneration()) return;
    return register("unread-workspace", () => unreadWorkspaceGeneration() ? {
      description: "上次工作区尚未读回。退出将丢弃其中未保存的内容。",
      preserveOnNavigate: true,
      discard: () => undefined,
    } : null);
  }, [register]);
  const paths = useCallback(() => {
    const result = new Set(entries.current.keys());
    if (settingsBlocker(pathRef.current)) result.add(pathRef.current);
    return [...result];
  }, []);
  const wouldBlock = useCallback((targets: readonly string[], reason: ProtectionReason | "hibernate" = "close") =>
    targets.some(path => settingsBlocker(path) || [...(entries.current.get(path)?.values() ?? [])].some(entry => {
      return blocksWorkspaceAction(path, entry.current(), reason);
    })), []);
  const request = useCallback(async (targets: readonly string[], action: () => void | Promise<void>, reason: ProtectionReason = "close") => {
    if (prompt.current || requesting.current) return false;
    requesting.current = true;
    const release = acquireWorkspaceLease("", "pending");
    try {
      const protectionsFor = (path: string) => [...(entries.current.get(path)?.values() ?? [])]
        .map(entry => entry.current()).filter((value): value is Protection =>
          !!value && (reason !== "navigate" || !value.preserveOnNavigate));
      const currentProtections = () => [...new Set(targets)].flatMap(protectionsFor);
      // A settings operation may cancel its native consumer on unmount. Keep
      // its original close/cancel UI available until it has actually settled.
      const path = pathRef.current;
      const state = targets.includes(path) ? settingsBlocker(path) : null;
      if (state && reason === "navigate" && (state !== "dirty" || !protectionsFor(path).length)) {
        toast.info(state === "dirty" ? "请先保存或关闭当前编辑。" : "请等待当前设置操作完成，或先取消操作。");
        return false;
      }
      // File-backed editors flush before navigation/close. Re-read the guards after
      // awaiting: edits made during saving must still keep the workspace open.
      for (const protection of currentProtections()) {
        if (!protection.save) continue;
        try { await protection.save(); }
        // A failed save must keep the buffer, but must not trap the user here.
        // The remaining guard below requires explicit consent before discarding it.
        catch (error) { toast.error(message(error)); }
      }
      const protections = currentProtections();
      const exit = reason === "close" && targets.includes(path) ? settingsExitBlocker(path) : null;
      const descriptions = protections.map(entry => entry.description);
      if (exit === "pending") descriptions.push("设置操作尚未完成，退出可能中断操作。");
      if (exit === "dirty" && !protectionsFor(path).length) descriptions.push("设置表单存在未保存的修改。");
      if (!descriptions.length) { await action(); return true; }
      return await new Promise<boolean>((resolve) => {
        const value = { descriptions, discard: protections.map((entry) => entry.discard), action, resolve };
        prompt.current = value; setPending(value);
      });
    } finally {
      requesting.current = false;
      release();
      refreshWorkspaceGuards();
    }
  },[]);
  const draftExit = useCallback((id: string) => {
    const registered = [...(entries.current.get("/schedule")?.values() ?? [])]
      .some(entry => entry.current()?.recovered?.unsaved)
      || [...(entries.current.get("/database")?.values() ?? [])].some(entry => entry.current()?.databaseFileId)
      || [...(entries.current.get("/api")?.values() ?? [])].some(entry => entry.current()?.collectionObserver);
    const targets = paths();
    if (!unreadWorkspaceGeneration() && (!registered || !isWorkspaceResumeReady())) return;
    if (!wouldBlock(targets, "close")) return;
    void request(targets, async () => {
      data(await commands.requestApplicationClose(id, null, false));
    }).catch(error => toast.error(message(error)));
  }, [paths, request, wouldBlock]);
  const hide = useWindowResidency(
    () => pathRef.current, () => !requesting.current && !wouldBlock(paths(), "hibernate"), closeReady, draftExit,
  );
  const installUpdate = useCallback(async (token: string, id: string) => {
    if (updating.current) return;
    updating.current = true;
    const release = acquireWorkspaceLease("", "pending");
    let rollback: (() => void) | null = null;
    try {
      // Only invoke existing save hooks. A discard callback can run a queued
      // mutation or delete a file, so unpersisted drafts simply expire on exit.
      const cloud: Promise<void>[] = [];
      for (const [path, group] of entries.current) {
        for (const entry of group.values()) {
          const save = entry.current()?.save;
          if (!save) continue;
          const result = Promise.resolve().then(save);
          if (path === "/files/drafts") cloud.push(result);
          else void result.catch(() => undefined);
        }
      }
      await Promise.all(cloud);
      rollback = prepareUpdateResume(pathRef.current);
      if (!rollback) toast.warning("未能保存工作区布局，更新后将打开默认页面。");
      data(await commands.requestApplicationClose(token, id, false));
    } catch (error) {
      rollback?.();
      updating.current = false;
      throw error;
    } finally {
      release();
    }
  }, []);
  const finish = (allowed: boolean) => { const value = prompt.current; prompt.current = null; setPending(null); value?.resolve(allowed); };
  useEffect(() => {
    const beforeUnload = (event: BeforeUnloadEvent) => { if (!updating.current && [...entries.current.values()].some(group => [...group.values()].some(entry => entry.current()))) { event.preventDefault(); event.returnValue = ""; } };
    window.addEventListener("beforeunload",beforeUnload);
    return () => { window.removeEventListener("beforeunload",beforeUnload); prompt.current?.resolve(false); prompt.current = null; };
  },[]);
  useEffect(() => {
    if (!isTauri()) return;
    setCloseReady(false);
    return attachWindowCloseGuard(
      async (token) => {
        const disposition = await hide(token);
        if (disposition.hidden) return;
        if (disposition.updateInstallId) {
          await installUpdate(token, disposition.updateInstallId);
          return;
        }
        if (hasUnregisteredScheduleDraft()) return;
        await request(paths(), async () => {
          data(await commands.requestApplicationClose(token, null, false));
        });
      },
      () => setCloseReady(true),
      (error) => { toast.error(message(error)); },
    );
  },[hide,installUpdate,paths,request]);
  return <context.Provider value={{register,wouldBlock,request,paths,closeReady,busy:isRequesting}}>
    {children}
    <ConfirmDialog open={pending !== null} title="放弃未保存修改" description={pending?.descriptions.join("\n") ?? ""} confirmLabel="放弃并继续" pending={busy} onOpenChange={(open) => { if (!open) finish(false); }} onConfirm={async () => {
      const value = prompt.current; if (!value || busy) return; setBusy(true);
      try { for (const discard of value.discard) await discard(); await value.action(); finish(true); }
      catch (error) { toast.error(message(error)); }
      finally { setBusy(false); }
    }} />
  </context.Provider>;
}
export function useWorkspaceProtection() {
  const value = useContext(context);
  if (!value) throw new Error("页面离开保护需要 WorkspaceProtectionProvider。");
  return value;
}
export function useProtectWorkspace(path: string, current: () => Protection | null) {
  const { register } = useWorkspaceProtection();
  const latest = useRef(current);
  useLayoutEffect(() => { latest.current = current; });
  useLayoutEffect(() => register(path, () => latest.current()), [path, register]);
  useWorkspaceGuard(path, () => blocksWorkspaceAction(path, latest.current(), "hibernate"));
}

// Drafts owned only by a tab survive switching and splitting. An explicit
// close asks for consent and ends that ownership. Native operations hold
// their own independent lease until they settle, including after discard.
export function useWorkspaceTabDraft(
  path: string,
  dirty: boolean | (() => boolean),
  description: string,
  discard: () => void,
) {
  const tab = workspaceTabPath(path);
  const open = useWorkspaceTabsStore(state => state.tabPaths.includes(tab));
  useProtectWorkspace(tab, () => open && (typeof dirty === "function" ? dirty() : dirty)
    ? { description, discard, preserveOnNavigate: true }
    : null);
}
