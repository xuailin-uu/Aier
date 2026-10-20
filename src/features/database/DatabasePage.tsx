import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { Copy, Database, Pencil, Plus, RefreshCw, Trash2, Unplug, Plug } from "lucide-react";
import { Collapsible } from "radix-ui";
import { toast } from "sonner";

import { useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { ConfirmDialog } from "../../components/ui";
import { commands, type DatabaseConnectionState, type DatabaseConnectionView } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";
import { ConnectionDialog } from "./ConnectionDialog";
import { ObjectBrowser } from "./ObjectBrowser";
import { QueryWorkspace, type QueryWorkspaceHandle } from "./QueryWorkspace";
import "./database.css";

const states: Record<DatabaseConnectionState, string> = { disconnected: "未连接", connecting: "连接中", connected: "已连接", closing: "释放中", failed: "连接失败" };

export function DatabasePage() {
  const client = useQueryClient();
  const protection = useWorkspaceProtection();
  const location = useLocation();
  const active = location.pathname === "/database";
  const inSplit = useWorkspaceTabsStore((state) => state.split?.path === "/database");
  const visible = !location.pathname.startsWith("/settings") && (active || inSplit);
  const query = useQuery({ queryKey: ["database-connections"], queryFn: () => databaseData(commands.listDatabaseConnections()), refetchInterval: visible ? 2000 : false, enabled: visible, retry: false });
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const selected = query.data?.find((connection) => connection.id === selectedId) ?? null;
  const [dialog, setDialog] = useState<{ connection: DatabaseConnectionView | null } | null>(null);
  const [closingConnection, setClosingConnection] = useState<DatabaseConnectionView | null>(null);
  const [deleting, setDeleting] = useState<DatabaseConnectionView | null>(null);
  const [pending, setPending] = useState(false);
  const workspace = useRef<QueryWorkspaceHandle>(null);
  const [queryStatus, setQueryStatus] = useState({ left: "", right: "" });
  const updateQueryStatus = useCallback((left: string, right: string) => { setQueryStatus((current) => current.left === left && current.right === right ? current : { left, right }); }, []);
  const [rightSlot, setRightSlot] = useState<HTMLElement | null>(null);
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const databases = useQuery({ queryKey: ["connection-databases", selectedId], queryFn: () => databaseData(commands.listConnectionDatabases(selectedId ?? "")), enabled: visible && selected?.state === "connected", staleTime: 60_000, gcTime: 60_000, retry: false });
  useEffect(() => { setSlot(document.getElementById("bottom-status-bar-left-slot")); setRightSlot(document.getElementById("bottom-status-bar-right-slot")); }, []);
  async function refresh() { await client.invalidateQueries({ queryKey: ["database-connections"] }); }
  async function run(action: () => Promise<unknown>) {
    setPending(true);
    try { await action(); } catch (error) { toast.error(databaseError(error)); }
    finally { setPending(false); await refresh(); }
  }
  return <section className="database-page" aria-label="数据库连接管理">
    <aside className="database-page__sidebar" aria-label="连接列表">
      <div className="database-page__toolbar"><strong>连接</strong><button className="button button--primary" onClick={() => setDialog({ connection: null })}><Plus size={15} />新建连接</button><button className="icon-button" aria-label="刷新连接列表" onClick={() => { void refresh(); }}><RefreshCw size={15} /></button></div>
      {query.isPending && <p role="status">正在读取连接…</p>}
      {query.error && <p role="alert">{databaseError(query.error)}</p>}
      <div className="database-page__connections">{query.data?.map((connection) => <button key={connection.id} className="database-page__connection" aria-pressed={connection.id === selectedId} onClick={() => setSelectedId(connection.id)}><Database size={16} /><span>{connection.config.name}<small>{states[connection.state]}</small></span></button>)}</div>
      {query.data?.length === 0 && <p className="database-muted">新建连接以管理 MySQL 数据库。</p>}
      {visible && selected?.state === "connected" && <>
        {databases.isPending && <p role="status">正在读取数据库…</p>}{databases.error && <p role="alert">{databaseError(databases.error)}</p>}
        <ObjectBrowser key={selected.id} connectionId={selected.id} databases={(databases.data ?? []).filter((name) => selected.config.visibleDatabases.length > 0 ? selected.config.visibleDatabases.includes(name) : !["information_schema", "performance_schema", "mysql", "sys"].includes(name))} onQuery={(database, table) => workspace.current?.open(database, table)} />
      </>}
    </aside>
    <div className="database-page__content">
      {selected ? <>
        <div className="database-page__toolbar"><h2>{selected.config.name}</h2>
          {selected.state === "connected" || selected.state === "connecting" || selected.state === "closing" ? <button className="button button--secondary" disabled={pending} onClick={() => setClosingConnection(selected)}><Unplug size={15} />关闭连接</button> : <button className="button button--primary" disabled={pending} onClick={() => { void run(() => databaseData(commands.connectDatabase(selected.id))); }}><Plug size={15} />连接</button>}
          <button className="button database-page__edit" disabled={pending} onClick={() => { void protection.request(["/database"], () => setDialog({ connection: selected })); }}><Pencil size={15} />编辑</button>
          <button className="button button--secondary" disabled={pending} onClick={() => { void run(async () => { const copy = await databaseData(commands.copyDatabaseConnection(selected.id)); setSelectedId(copy.id); setDialog({ connection: copy }); }); }}><Copy size={15} />复制</button>
          <button className="button database-page__delete" disabled={pending} onClick={() => setDeleting(selected)}><Trash2 size={15} />删除连接</button>
        </div>
        <Collapsible.Root className="database-page__connection-info"><Collapsible.Trigger className="button button--secondary">连接详情</Collapsible.Trigger><Collapsible.Content><dl className="database-page__details"><dt>地址</dt><dd>{selected.config.host}:{selected.config.port}</dd><dt>用户名</dt><dd>{selected.config.username}</dd><dt>状态</dt><dd>{states[selected.state]}{selected.lastErrorCode && ` · ${selected.lastErrorCode}`}</dd><dt>备注</dt><dd>{selected.config.note || "—"}</dd></dl></Collapsible.Content></Collapsible.Root>
      </> : <p className="database-muted">从左侧选择连接，或新建连接。</p>}
      <QueryWorkspace ref={workspace} connections={query.data ?? []} selectedConnectionId={selectedId} active={visible} onStatus={updateQueryStatus} />
    </div>
    {dialog && <ConnectionDialog connection={dialog.connection} onClose={() => setDialog(null)} onSaved={() => { void refresh(); void client.invalidateQueries({ queryKey: ["connection-databases"] }); }} />}
    <ConfirmDialog open={closingConnection !== null} title="关闭连接" description={`将关闭“${closingConnection?.config.name ?? ""}”及其所有查询会话，并停止正在执行的任务。未提交的事务数据随连接结束回滚；已提交操作、DDL 和非事务表操作无法撤销。`} confirmLabel="关闭连接" confirmVariant="primary" pending={pending} onOpenChange={(open) => { if (!open) setClosingConnection(null); }} onConfirm={async () => { if (!closingConnection) return; const id = closingConnection.id; await protection.request(["/database"], () => run(async () => { await databaseData(commands.closeDatabaseConnection(id)); client.removeQueries({queryKey:["connection-databases",id]}); setClosingConnection(null); })); }} />
    <ConfirmDialog open={deleting !== null} title="删除连接" description={`将删除“${deleting?.config.name ?? ""}”的本地配置与已保存凭据，并关闭活动连接；未提交的事务数据会回滚，已提交操作、DDL 和非事务表操作无法撤销。数据库服务器上的数据会保留。`} pending={pending} onOpenChange={(open) => { if (!open) setDeleting(null); }} onConfirm={async () => { if (!deleting) return; await protection.request(["/database"], () => run(async () => { await databaseData(commands.deleteDatabaseConnection(deleting.id)); client.removeQueries({ queryKey: ["connection-databases", deleting.id] }); setDeleting(null); setSelectedId(null); })); }} />
    {active && rightSlot && queryStatus.right && createPortal(<span>{queryStatus.right}</span>, rightSlot)}
    {active && slot && createPortal(<span>{queryStatus.left || (selected ? `${selected.config.name} · ${states[selected.state]}` : `${query.data?.length ?? 0} 个连接`)}</span>, slot)}
  </section>;
}
