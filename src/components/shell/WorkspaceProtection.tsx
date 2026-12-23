import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation } from "react-router-dom";
import { prepareResume } from "../../lib/workspace-resources";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "sonner";
import { commands } from "../../lib/ipc/bindings";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { createWindowCloseGuardLifecycle } from "../../lib/window-close-guard";

type ProtectionReason = "navigate" | "close";
type Protection = { description: string; discard: () => void | Promise<void>; save?: () => Promise<void>; preserveOnNavigate?: boolean };
type Entry = { owner: symbol; current: () => Protection | null };
type Pending = { descriptions: string[]; discard: Array<() => void | Promise<void>>; action: () => void | Promise<void>; resolve: (allowed: boolean) => void };
type Context = {
  register: (path: string, current: () => Protection | null) => () => void;
  wouldBlock: (paths: readonly string[], reason?: ProtectionReason) => boolean;
  request: (paths: readonly string[], action: () => void | Promise<void>, reason?: ProtectionReason) => Promise<boolean>;
  paths: () => string[];
  closeReady: boolean;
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
  pathRef.current = pathname;
  const entries = useRef(new Map<string, Map<symbol, Entry>>());
  const prompt = useRef<Pending | null>(null);
  const requesting = useRef(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const [closeReady, setCloseReady] = useState(!isTauri());
  const register = useCallback((path: string, current: () => Protection | null) => {
    if (entries.current.size >= 12 && !entries.current.has(path)) throw new Error("页面离开保护已达到 12 项上限。");
    const owner = Symbol(path);
    const group = entries.current.get(path) ?? new Map<symbol, Entry>();
    if (group.size >= 8) throw new Error("同一工作页面的离开保护最多 8 项。");
    group.set(owner, { owner, current }); entries.current.set(path, group);
    return () => { const group = entries.current.get(path); group?.delete(owner); if (group?.size === 0) entries.current.delete(path); };
  },[]);
  const paths = useCallback(() => [...entries.current.keys()],[]);
  const wouldBlock = useCallback((targets: readonly string[], reason: ProtectionReason = "close") => targets.some((path) => { return [...(entries.current.get(path)?.values() ?? [])].some(entry => { const protection = entry.current(); return !!protection && (reason !== "navigate" || !protection.preserveOnNavigate); }); }),[]);
  const request = useCallback(async (targets: readonly string[], action: () => void | Promise<void>, reason: ProtectionReason = "close") => {
    if (prompt.current || requesting.current) return false;
    requesting.current = true;
    try {
      const currentProtections = () => [...new Set(targets)].flatMap((path) => [...(entries.current.get(path)?.values() ?? [])].map(entry => entry.current())).filter((value): value is Protection => !!value && (reason !== "navigate" || !value.preserveOnNavigate));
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
      if (protections.length === 0) { await action(); return true; }
      return await new Promise<boolean>((resolve) => {
        const value = { descriptions: protections.map((entry) => entry.description), discard: protections.map((entry) => entry.discard), action, resolve };
        prompt.current = value; setPending(value);
      });
    } finally { requesting.current = false; }
  },[]);
  const finish = (allowed: boolean) => { const value = prompt.current; prompt.current = null; setPending(null); value?.resolve(allowed); };
  useEffect(() => {
    const beforeUnload = (event: BeforeUnloadEvent) => { if ([...entries.current.values()].some(group => [...group.values()].some(entry => entry.current()))) { event.preventDefault(); event.returnValue = ""; } };
    window.addEventListener("beforeunload",beforeUnload);
    return () => { window.removeEventListener("beforeunload",beforeUnload); prompt.current?.resolve(false); prompt.current = null; };
  },[]);
  useEffect(() => {
    if (!isTauri()) return;
    setCloseReady(false);
    return attachWindowCloseGuard(
      async (token) => {
        const canHibernate = !requesting.current && !wouldBlock(paths()) && prepareResume(pathRef.current);
        const disposition = data(await commands.hideForAiSchedules(canHibernate));
        if (disposition.hidden) return;
        await request(paths(), async () => {
          data(await commands.requestApplicationClose(token, disposition.updateInstallId));
        });
      },
      () => setCloseReady(true),
      (error) => { toast.error(message(error)); },
    );
  },[paths,request,wouldBlock]);
  return <context.Provider value={{register,wouldBlock,request,paths,closeReady}}>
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
  const {register} = useWorkspaceProtection(); const latest = useRef(current); latest.current = current;
  useEffect(() => register(path,() => latest.current()),[path,register]);
}
