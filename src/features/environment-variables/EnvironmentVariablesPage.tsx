import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, LoaderCircle, MoreHorizontal, Plus, RefreshCw, RotateCcw, Search, X } from "lucide-react";
import { toast } from "sonner";
import { Tabs } from "radix-ui";
import {
  ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../components/ui";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import { commands } from "../../lib/ipc/bindings";
import type { EnvironmentVariableRow, EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { environmentCommandData, environmentErrorMessage } from "./ipc";
import { filterEnvironmentRows, type EnvironmentScopeFilter } from "./model";
import { VariableDialog } from "./EnvironmentVariableDialogs";
import { EnvironmentVariablesTable } from "./EnvironmentVariablesTable";
import { EnvironmentPathManager } from "./EnvironmentPathManager";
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
  const [scope, setScope] = useState<EnvironmentScopeFilter>("all");
  const [editing, setEditing] = useState<EnvironmentVariableRow | "new" | null>(null);
  const [tab, setTab] = useState("variables");
  const [pathVisited, setPathVisited] = useState(false);
  const [pathStatus, setPathStatus] = useState("");
  const [deleting, setDeleting] = useState<EnvironmentVariableRow | null>(null);
  const [busy, setBusy] = useState(false);
  const [statusTargets, setStatusTargets] = useState<StatusBarTargets>(() => resolveStatusBarTargets(location.pathname));
  const snapshot = query.data;
  const variableRows = useMemo(() => filterEnvironmentRows(snapshot?.rows ?? [], deferredSearch, scope).filter(row => !row.isPath), [deferredSearch, scope, snapshot?.rows]);
  const totalRows = useMemo(() => snapshot?.rows.filter(row => (scope === "all" || row.scope === scope) && !row.isPath).length ?? 0, [scope, snapshot?.rows]);
  const availableSources = useMemo(() => (snapshot?.sources ?? []).filter(source => source.state === "available" && source.editable), [snapshot?.sources]);
  const scopeLabel = scope === "all" ? "全部" : scope === "windowsUser" ? "用户变量" : "系统变量";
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
  const openDirectory = async (row: Pick<EnvironmentVariableRow, "scope" | "distribution" | "name">, path: string) => {
    try { await environmentCommandData(commands.openEnvironmentDirectory({ scope: row.scope, distribution: row.distribution, variableName: row.name, path })); }
    catch (error) { toast.error("无法打开目录", { description: environmentErrorMessage(error) }); }
  };

  return <Tabs.Root value={tab} onValueChange={next => { setTab(next); if (next === "path") setPathVisited(true); }} className="environment-variables-page" aria-label="环境变量管理">
    {statusTargets && createPortal(<span role="status">{tab === "path" ? pathStatus : scopeLabel}{tab === "variables" && snapshot ? ` · 显示 ${variableRows.length} / ${totalRows} 个普通变量` : !snapshot ? query.isError ? " · 读取失败" : " · 正在读取…" : ""}</span>, statusTargets.left)}
    {statusTargets && (busy || query.isFetching || query.isError) && createPortal(<span role="status">{busy ? "正在保存修改…" : query.isFetching ? "正在刷新…" : snapshot ? "刷新失败，显示上次读取结果" : "读取失败"}</span>, statusTargets.right)}
    <header className="environment-variables-header">
      <Tabs.List className="environment-tabs" aria-label="管理类型">
        <Tabs.Trigger value="variables" disabled={busy || editing !== null || deleting !== null}>环境变量</Tabs.Trigger><Tabs.Trigger value="path" disabled={busy || editing !== null || deleting !== null}>PATH 管理</Tabs.Trigger>
      </Tabs.List>
    </header>
    <Tabs.Content value="variables" className="environment-tab-panel">
    <div className="environment-variables-toolbar">
      <div className="environment-toolbar-filter-row">
        <label className="search-field environment-search"><Search size={16} aria-hidden="true" /><span className="sr-only">过滤环境变量</span>
          <input ref={searchInput} type="search" value={search} placeholder="搜索变量或值" onChange={event => setSearch(event.target.value)} />
          {search && <button className="icon-button environment-search-clear" type="button" aria-label="清除搜索" title="清除搜索" onClick={() => { setSearch(""); searchInput.current?.focus(); }}><X size={14} aria-hidden="true" /></button>}
        </label>
        <Select value={scope} onValueChange={next => { if (next === "all" || next === "windowsUser" || next === "windowsSystem") setScope(next); }}>
          <SelectTrigger className="environment-scope-select" aria-label="环境变量来源"><SelectValue /></SelectTrigger>
          <SelectContent className="environment-scroll-surface"><SelectItem value="all">全部</SelectItem><SelectItem value="windowsUser">用户变量</SelectItem><SelectItem value="windowsSystem">系统变量</SelectItem></SelectContent>
        </Select>
        <div className="environment-toolbar-actions">
          <button className="icon-button environment-toolbar-icon" type="button" aria-label="刷新环境变量" title="刷新" disabled={busy || query.isFetching} onClick={() => void refresh()}><RefreshCw className={query.isFetching ? "is-spinning" : undefined} size={16} aria-hidden="true" /></button>
          <button className="icon-button environment-toolbar-icon" aria-label="新建变量" title="新建变量" type="button" disabled={busy || availableSources.length === 0} onClick={event => { returnFocus.current = event.currentTarget; setEditing("new"); }}><Plus size={16} aria-hidden="true" /></button>
          <DropdownMenu><DropdownMenuTrigger asChild><button className="icon-button environment-toolbar-icon" type="button" aria-label="环境变量的更多操作" title="更多操作" disabled={busy}><MoreHorizontal size={16} aria-hidden="true" /></button></DropdownMenuTrigger>
            <DropdownMenuContent className="environment-scroll-surface" align="end">
              <DropdownMenuItem onSelect={() => void openSettings()}><ExternalLink size={16} aria-hidden="true" />系统设置</DropdownMenuItem>
              <DropdownMenuItem disabled={busy || !snapshot?.restoreAvailable} onSelect={restore}><RotateCcw size={16} aria-hidden="true" />{snapshot?.restoreLabel ?? "撤销最近修改"}</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>

      </div>
    </div>
    {!snapshot ? query.isError ? <div className="environment-state environment-state--error" role="alert"><span>{environmentErrorMessage(query.error)}</span><button className="button button--secondary" type="button" disabled={query.isFetching} onClick={() => void refresh()}>重试</button></div> : <div className="environment-state" role="status"><LoaderCircle className="is-spinning" size={18} aria-hidden="true" />正在读取 Windows 环境变量…</div> : <>
      {query.isError && <div className="environment-refresh-error" role="alert"><span>刷新失败，已保留上次读取结果：{environmentErrorMessage(query.error)}</span><button className="button button--secondary" type="button" disabled={busy || query.isFetching} onClick={() => void refresh()}>重试</button></div>}
      {(snapshot.sources.some(source => source.state === "unavailable") || snapshot.truncated) && <div className="environment-source-notices" aria-label="数据源状态">
        {snapshot.sources.filter(source => source.state === "unavailable").map(source => <span key={`${source.scope}:${source.distribution ?? "windows"}`}>{source.label}：{source.message ?? "不可用"}</span>)}
        {snapshot.truncated && <span>变量数量超过安全上限，当前结果已截断</span>}
      </div>}
      <EnvironmentVariablesTable key={`${scope}:${deferredSearch}`} rows={variableRows} busy={busy} searching={Boolean(deferredSearch.trim())} onEdit={setEditing} onDelete={setDeleting} onOpenDirectory={openDirectory} onActionFocus={element => { returnFocus.current = element; }} />
    </>}
    {editing !== null && <VariableDialog target={editing} sources={availableSources} preferredScope={scope === "all" ? "windowsUser" : scope} onClose={() => setEditing(null)} onSaved={next => { updateSnapshot(next); setEditing(null); }} onPendingChange={setBusy} onReturnFocus={restoreFocus} />}
    </Tabs.Content>
    <Tabs.Content value="path" forceMount className="environment-tab-panel">
      {pathVisited && (snapshot ? <EnvironmentPathManager snapshot={snapshot} busy={busy} onPendingChange={setBusy} onSaved={updateSnapshot} onOpenDirectory={openDirectory} onStatusChange={setPathStatus} /> : <div className="environment-state" role="status">{query.isError ? "读取失败，请返回环境变量页重试" : "正在读取 Windows 环境变量…"}</div>)}
    </Tabs.Content>
    <ConfirmDialog open={deleting !== null} title="删除环境变量" description={`将从 ${deleting?.sourceLabel ?? ""} 删除“${deleting?.name ?? ""}”。删除后可撤销最近一次修改。`} contentClassName="workspace-dialog" confirmLabel="确认删除" pendingLabel="删除中…" pending={busy} onOpenChange={open => { if (!open) { setDeleting(null); restoreFocus(); } }} onConfirm={async () => { remove(); await mutation.current; }} />
  </Tabs.Root>;
}
