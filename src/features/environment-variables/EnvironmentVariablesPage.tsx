import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, LoaderCircle, MoreHorizontal, Plus, RefreshCw, RotateCcw, Search, X } from "lucide-react";
import { toast } from "sonner";
import {
  ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
  ToggleGroup, ToggleGroupItem,
} from "../../components/ui";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { commands } from "../../lib/ipc/bindings";
import type { EnvironmentVariableRow, EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { environmentCommandData, environmentErrorMessage } from "./ipc";
import { filterEnvironmentRows, type WindowsEnvironmentScope } from "./model";
import { PathDialog, VariableDialog } from "./EnvironmentVariableDialogs";
import { EnvironmentVariablesTable } from "./EnvironmentVariablesTable";
import "./environment-variables.css";

const queryKey = ["environment-variables"] as const;
const workspacePath = "/system/environment";
type StatusBarTargets = { left: HTMLElement; right: HTMLElement } | null;

function resolveStatusBarTargets(path: string): StatusBarTargets {
  if (path !== workspacePath) return null;
  const left = document.getElementById("bottom-status-bar-left-slot");
  const right = document.getElementById("bottom-status-bar-right-slot");
  return left && right ? { left, right } : null;
}

export function EnvironmentVariablesPage() {
  const queryClient = useQueryClient();
  const location = useLocation();
  const query = useQuery({ queryKey, queryFn: () => environmentCommandData(commands.listEnvironmentVariables()) });
  const searchInput = useRef<HTMLInputElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const mutation = useRef<Promise<void> | null>(null);
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [scope, setScope] = useState<WindowsEnvironmentScope>("windowsUser");
  const [editing, setEditing] = useState<EnvironmentVariableRow | "new" | null>(null);
  const [pathEditing, setPathEditing] = useState<EnvironmentVariableRow | null>(null);
  const [deleting, setDeleting] = useState<EnvironmentVariableRow | null>(null);
  const [busy, setBusy] = useState(false);
  const [statusTargets, setStatusTargets] = useState<StatusBarTargets>(() => resolveStatusBarTargets(location.pathname));
  const snapshot = query.data;
  const variableRows = useMemo(() => filterEnvironmentRows(snapshot?.rows ?? [], deferredSearch, scope).filter(row => !row.isPath), [deferredSearch, scope, snapshot?.rows]);
  const totalRows = useMemo(() => snapshot?.rows.filter(row => row.scope === scope && !row.isPath).length ?? 0, [scope, snapshot?.rows]);
  const pathRow = snapshot?.rows.find(row => row.scope === scope && row.isPath) ?? null;
  const availableSources = useMemo(() => (snapshot?.sources ?? []).filter(source => source.state === "available" && source.editable), [snapshot?.sources]);
  const scopeLabel = scope === "windowsUser" ? "用户变量" : "系统变量";
  const restoreFocus = () => (returnFocus.current?.isConnected ? returnFocus.current : searchInput.current)?.focus();
  const updateSnapshot = (next: EnvironmentVariableSnapshot) => queryClient.setQueryData(queryKey, next);

  useEffect(() => {
    const next = resolveStatusBarTargets(location.pathname);
    // AppShell slots normally already exist on navigation. Preserve their
    // identity instead of repainting the page after its initial commit.
    setStatusTargets(current => current?.left === next?.left && current?.right === next?.right ? current : next);
  }, [location.pathname]);
  useProtectWorkspace(workspacePath, () => mutation.current ? {
    description: "环境变量修改正在保存", preserveOnNavigate: true,
    save: async () => { await mutation.current; }, discard: () => {},
  } : null);

  const runMutation = (action: () => Promise<void>, errorTitle: string) => {
    if (mutation.current || busy) return;
    setBusy(true);
    mutation.current = Promise.resolve().then(async () => {
      await queryClient.cancelQueries({ queryKey });
      await action();
    }).catch((error: unknown) => {
      toast.error(errorTitle, { description: environmentErrorMessage(error) });
    }).finally(() => { mutation.current = null; setBusy(false); });
  };
  const refresh = async () => {
    if (busy) return;
    try { await query.refetch({ throwOnError: true }); }
    catch (error) { toast.error("刷新环境变量失败", { description: environmentErrorMessage(error) }); }
  };
  const openSettings = async () => {
    try { await environmentCommandData(commands.openEnvironmentSettings()); }
    catch (error) { toast.error("无法打开系统设置", { description: environmentErrorMessage(error) }); }
  };
  const restore = () => runMutation(async () => {
    updateSnapshot(await environmentCommandData(commands.restoreEnvironmentVariableChange()));
    toast.success("已恢复上一次环境变量修改");
  }, "恢复失败");
  const remove = () => runMutation(async () => {
    if (!deleting) return;
    updateSnapshot(await environmentCommandData(commands.deleteEnvironmentVariable({ scope: deleting.scope, distribution: deleting.distribution, name: deleting.name, expectedValue: deleting.value })));
    toast.success(`已删除 ${deleting.name}`);
    setDeleting(null);
    restoreFocus();
  }, "删除失败");
  const openDirectory = async (row: EnvironmentVariableRow, path: string) => {
    try { await environmentCommandData(commands.openEnvironmentDirectory({ scope: row.scope, distribution: row.distribution, variableName: row.name, path })); }
    catch (error) { toast.error("无法打开目录", { description: environmentErrorMessage(error) }); }
  };

  return <section className="environment-variables-page" aria-labelledby="environment-variables-heading">
    {statusTargets && createPortal(<span role="status">{scopeLabel}{snapshot ? ` · 显示 ${variableRows.length} / ${totalRows} 个普通变量` : query.isError ? " · 读取失败" : " · 正在读取…"}</span>, statusTargets.left)}
    {statusTargets && (busy || query.isFetching || query.isError) && createPortal(<span role="status">{busy ? "正在保存修改…" : query.isFetching ? "正在刷新…" : snapshot ? "刷新失败，显示上次读取结果" : "读取失败"}</span>, statusTargets.right)}
    <header className="environment-variables-toolbar">
      <div className="environment-toolbar-main">
        <h1 id="environment-variables-heading">环境变量</h1>
        <div className="environment-toolbar-actions">
          <button className="icon-button environment-toolbar-icon" type="button" aria-label="刷新环境变量" title="刷新" disabled={busy || query.isFetching} onClick={() => void refresh()}><RefreshCw className={query.isFetching ? "is-spinning" : undefined} size={16} aria-hidden="true" /></button>
          <button className="button button--primary" type="button" disabled={busy || availableSources.length === 0} onClick={event => { returnFocus.current = event.currentTarget; setEditing("new"); }}><Plus size={16} aria-hidden="true" />新建变量</button>
          <DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button environment-toolbar-icon" type="button" aria-label="环境变量的更多操作" title="更多操作" disabled={busy}><MoreHorizontal size={16} aria-hidden="true" /></button></DropdownMenuTrigger>
            <DropdownMenuContent className="environment-scroll-surface" align="end">
              <DropdownMenuItem onSelect={() => void openSettings()}><ExternalLink size={16} aria-hidden="true" />系统设置</DropdownMenuItem>
              <DropdownMenuItem disabled={busy || !snapshot?.restoreAvailable} onSelect={restore}><RotateCcw size={16} aria-hidden="true" />{snapshot?.restoreLabel ?? "撤销最近修改"}</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
      <div className="environment-toolbar-filter-row">
        <label className="search-field environment-search"><Search size={16} aria-hidden="true" /><span className="sr-only">过滤环境变量</span>
          <input ref={searchInput} type="search" value={search} placeholder="搜索变量或值" onChange={event => setSearch(event.target.value)} />
          {search && <button className="icon-button environment-search-clear" type="button" aria-label="清除搜索" title="清除搜索" onClick={() => { setSearch(""); searchInput.current?.focus(); }}><X size={14} aria-hidden="true" /></button>}
        </label>
        <div className="environment-scope-controls">
          <ToggleGroup type="single" value={scope} className="environment-scope-filter" aria-label="环境变量范围" onValueChange={next => { if (next === "windowsUser" || next === "windowsSystem") setScope(next); }}>
            <ToggleGroupItem value="windowsUser">用户变量</ToggleGroupItem><ToggleGroupItem value="windowsSystem">系统变量</ToggleGroupItem>
          </ToggleGroup>
          <button className="button button--secondary environment-path-manage" type="button" disabled={busy || !pathRow} title={pathRow ? `管理 ${pathRow.sourceLabel} Path` : "当前范围没有 Path 变量"} onClick={event => { returnFocus.current = event.currentTarget; if (pathRow) setPathEditing(pathRow); }}>Path 管理</button>
        </div>
      </div>
    </header>
    {!snapshot ? query.isError ? <div className="environment-state environment-state--error" role="alert"><span>{environmentErrorMessage(query.error)}</span><button className="button button--secondary" type="button" disabled={query.isFetching} onClick={() => void refresh()}>重试</button></div> : <div className="environment-state" role="status"><LoaderCircle className="is-spinning" size={18} aria-hidden="true" />正在读取 Windows 环境变量…</div> : <>
      {query.isError && <div className="environment-refresh-error" role="alert"><span>刷新失败，已保留上次读取结果：{environmentErrorMessage(query.error)}</span><button className="button button--secondary" type="button" disabled={busy || query.isFetching} onClick={() => void refresh()}>重试</button></div>}
      {(snapshot.sources.some(source => source.state === "unavailable") || snapshot.truncated) && <div className="environment-source-notices" aria-label="数据源状态">
        {snapshot.sources.filter(source => source.state === "unavailable").map(source => <span key={`${source.scope}:${source.distribution ?? "windows"}`}>{source.label}：{source.message ?? "不可用"}</span>)}
        {snapshot.truncated && <span>变量数量超过安全上限，当前结果已截断</span>}
      </div>}
      <EnvironmentVariablesTable key={`${scope}:${deferredSearch}`} rows={variableRows} busy={busy} searching={Boolean(deferredSearch.trim())} onEdit={setEditing} onDelete={setDeleting} onOpenDirectory={openDirectory} onActionFocus={element => { returnFocus.current = element; }} />
    </>}
    {editing !== null && <VariableDialog target={editing} sources={availableSources} preferredScope={scope} onClose={() => setEditing(null)} onSaved={next => { updateSnapshot(next); setEditing(null); }} onPendingChange={setBusy} onReturnFocus={restoreFocus} />}
    {pathEditing !== null && <PathDialog row={pathEditing} onClose={() => setPathEditing(null)} onSaved={next => { updateSnapshot(next); setPathEditing(null); }} onPendingChange={setBusy} onReturnFocus={restoreFocus} onOpenDirectory={openDirectory} onDelete={row => { setPathEditing(null); setDeleting(row); }} />}
    <ConfirmDialog open={deleting !== null} title="删除环境变量" description={`将从 ${deleting?.sourceLabel ?? ""} 删除“${deleting?.name ?? ""}”。删除后可撤销最近一次修改。`} contentClassName="workspace-dialog" confirmLabel="确认删除" pendingLabel="删除中…" pending={busy} onOpenChange={open => { if (!open) { setDeleting(null); restoreFocus(); } }} onConfirm={async () => { remove(); await mutation.current; }} />
  </section>;
}
