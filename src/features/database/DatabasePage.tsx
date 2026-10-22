import { DatabaseCommandLine } from "./DatabaseCommandLine";
import { useDatabaseNotice } from "./use-database-notice";
import { LoaderCircle } from "lucide-react";
import { filterConnectionDatabases } from "./database-filter";
import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { toast } from "sonner";

import { useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { ConfirmDialog, ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../../components/ui";
import { commands, type DatabaseConnectionState, type DatabaseConnectionView } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";
import { ConnectionDialog } from "./ConnectionDialog";
import { ObjectBrowser } from "./ObjectBrowser";
import { DatabaseOperationDialog } from "./DatabaseOperationDialog";
import { TableDesignDialog } from "./TableDesignDialog";
import { DatabaseFileTaskDialog, type DatabaseFileOperation } from "./DatabaseFileTaskDialog";
import { RedisWorkbench } from "./RedisWorkbench";
import { MongoWorkbench } from "./MongoWorkbench";
import { QueryWorkspace, type QueryWorkspaceHandle } from "./QueryWorkspace";
import "./database.css";

const states: Record<DatabaseConnectionState, string> = { disconnected: "未连接", connecting: "连接中", connected: "已连接", closing: "释放中", failed: "连接失败" };
type TableAction = "create" | "design" | "drop" | "rename" | "copy";

export function DatabasePage() {
  const client = useQueryClient();
  const protection = useWorkspaceProtection();
  const location = useLocation();
  const active = location.pathname === "/database";
  const inSplit = useWorkspaceTabsStore((state) => state.split?.path === "/database");
  const visible = !location.pathname.startsWith("/settings") && (active || inSplit);
  const query = useQuery({ queryKey: ["database-connections"], queryFn: () => databaseData(commands.listDatabaseConnections()), refetchInterval: visible ? 2000 : false, enabled: visible, retry: false });
  useDatabaseNotice(query.error ? databaseError(query.error) : "");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [selectedDatabase, setSelectedDatabase] = useState<{ connectionId: string; database: string } | null>(null);
  const selected = query.data?.find((connection) => connection.id === selectedId) ?? null;
  const [dialog, setDialog] = useState<{ connection: DatabaseConnectionView | null } | null>(null);
  const [closingConnection, setClosingConnection] = useState<DatabaseConnectionView | null>(null);
  const [deleting, setDeleting] = useState<DatabaseConnectionView | null>(null);
  const [pending, setPending] = useState(false);
  const [databaseOperation, setDatabaseOperation] = useState<{ connectionId: string; action: "create" | "alter" | "drop"; database: string | undefined } | null>(null);
  const [tableOperation, setTableOperation] = useState<{ connectionId: string; engine: DatabaseConnectionView["config"]["engine"]; action: TableAction; database: string; table: string | null; copyData: boolean; schema: string | null } | null>(null);
  const [createMongoDatabase, setCreateMongoDatabase] = useState<string | null>(null);
  const [commandLine, setCommandLine] = useState<{ connectionId: string; database: string | null } | null>(null);
  const [fileOperation, setFileOperation] = useState<DatabaseFileOperation | null>(null);
  const [objectRevision, setObjectRevision] = useState(0);
  const workspace = useRef<QueryWorkspaceHandle>(null);
  const [queryStatus, setQueryStatus] = useState({ left: "", right: "" });
  const updateQueryStatus = useCallback((left: string, right: string) => { setQueryStatus((current) => current.left === left && current.right === right ? current : { left, right }); }, []);
  const [rightSlot, setRightSlot] = useState<HTMLElement | null>(null);
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const databases = useQuery({ queryKey: ["connection-databases", selectedId], queryFn: () => databaseData(commands.listConnectionDatabases(selectedId ?? "")), enabled: visible && selected?.state === "connected", staleTime: 60_000, gcTime: 60_000, retry: false });
  const visibleDatabases = selected ? filterConnectionDatabases(selected.config, databases.data ?? []) : [];
  useEffect(() => { setSlot(document.getElementById("bottom-status-bar-left-slot")); setRightSlot(document.getElementById("bottom-status-bar-right-slot")); }, []);
  async function refresh() { await client.invalidateQueries({ queryKey: ["database-connections"] }); }
  async function run(action: () => Promise<unknown>) {
    setPending(true);
    try { await action(); } catch (error) { toast.error(databaseError(error)); }
    finally { setPending(false); await refresh(); }
  }
  return <section className="database-page" aria-label="数据库连接管理">
    <ResizablePanelGroup orientation="horizontal" className="database-page__layout">
    <ResizablePanel id="database-navigation" defaultSize="25%" minSize="180px" maxSize="45%" className="database-page__sidebar-panel">
    <aside className="database-page__sidebar" aria-label="连接与对象">
      {query.isPending && <span className="database-loading-overlay" role="status" aria-label="正在读取连接"><LoaderCircle className="is-spinning" size={18} /></span>}
      <ObjectBrowser key={objectRevision} connections={query.data ?? []} selectedConnectionId={selectedId} active={visible} pending={pending}
        onSelectConnection={(connectionId, database) => { setSelectedId(connectionId); setSelectedDatabase(database ? { connectionId, database } : null); }}
        onCreateConnection={() => setDialog({ connection: null })}
        onConnect={async (connectionId) => { await databaseData(commands.connectDatabase(connectionId)); await refresh(); }}
        onCloseConnection={setClosingConnection}
        onEditConnection={(connection) => { void protection.request(["/database"], () => setDialog({ connection })); }}
        onCopyConnection={(connection) => { void run(async () => { const copy = await databaseData(commands.copyDatabaseConnection(connection.id)); setSelectedId(copy.id); setDialog({ connection: copy }); }); }}
        onDeleteConnection={setDeleting}
        onRefresh={refresh}
        onQuery={(connectionId, database, table, schema) => { setSelectedId(connectionId); workspace.current?.open(database, table, schema, connectionId); }}
        onDesignTable={(connectionId, database, table, schema, category) => { setSelectedId(connectionId); workspace.current?.openDesign(connectionId, database, table, schema, category); }}
        onManageDatabase={(connectionId, action, database) => { if (action === "create" && query.data?.find((value) => value.id === connectionId)?.config.engine === "mongoDb") { setSelectedId(connectionId); setCreateMongoDatabase(connectionId); } else setDatabaseOperation({ connectionId, action, database }); }}
        onManageTable={(connectionId, action, database, table, copyData, schema) => { const connection = query.data?.find((value) => value.id === connectionId); if (action === "design" && table) { setSelectedId(connectionId); workspace.current?.openDesign(connectionId, database, table, schema); } else if (connection) setTableOperation({ connectionId, engine: connection.config.engine, action, database, table: table ?? null, copyData: copyData ?? false, schema: schema ?? null }); }}
        onCommandLine={(connectionId, database) => { setSelectedId(connectionId); setCommandLine({ connectionId, database: database ?? (selectedDatabase?.connectionId === connectionId ? selectedDatabase.database : null) }); }}
        onRunSqlFile={(connectionId, database) => setFileOperation({ kind: "import", connectionId, database })}
        onExport={(connectionId, database, table, schema) => setFileOperation({ kind: "export", connectionId, database, table: table ?? null, schema: schema ?? null })}
      />
    </aside>
    </ResizablePanel>
    <ResizableHandle className="database-page__separator" aria-label="调整数据库导航宽度" />
    <ResizablePanel id="database-workspace" minSize="320px" className="database-page__workspace-panel">
    <div className="database-page__content">
      <div className="database-page__sql-workspace" hidden={selected?.config.engine === "redis" || selected?.config.engine === "mongoDb"}><QueryWorkspace ref={workspace} connections={query.data ?? []} selectedConnectionId={selectedId} active={visible && selected?.config.engine !== "redis" && selected?.config.engine !== "mongoDb"} onStatus={updateQueryStatus} onTableChanged={(connectionId) => { setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", connectionId] }); }} /></div>
      {selected?.state === "connected" && selected.config.engine === "redis" && <RedisWorkbench key={selected.id + ":" + (selectedDatabase?.connectionId === selected.id ? selectedDatabase.database : "")} connectionId={selected.id} databases={visibleDatabases} initialDatabase={selectedDatabase?.connectionId === selected.id ? Number(selectedDatabase.database) : selected.config.redisDatabase ?? null} onStatus={updateQueryStatus} />}
      {selected?.state === "connected" && selected.config.engine === "mongoDb" && <MongoWorkbench key={selected.id + ":" + (selectedDatabase?.connectionId === selected.id ? selectedDatabase.database : "")} connectionId={selected.id} databases={visibleDatabases} initialDatabase={selectedDatabase?.connectionId === selected.id ? selectedDatabase.database : selected.config.mongoDatabase ?? null} createDatabaseOpen={createMongoDatabase === selected.id} onCreateDatabaseOpenChange={(open) => setCreateMongoDatabase(open ? selected.id : null)} onDatabaseCreated={() => { void client.invalidateQueries({ queryKey: ["connection-databases", selected.id] }); }} onStatus={updateQueryStatus} />}
    </div>
    </ResizablePanel>
    </ResizablePanelGroup>
    {commandLine && query.data?.find((value) => value.id === commandLine.connectionId) && <DatabaseCommandLine key={commandLine.connectionId} connection={query.data.find((value) => value.id === commandLine.connectionId)!} database={commandLine.database} onClose={() => { setCommandLine(null); void refresh(); }} />}
    {dialog && <ConnectionDialog connection={dialog.connection} onClose={() => setDialog(null)} onSaved={() => { void refresh(); void client.invalidateQueries({ queryKey: ["connection-databases"] }); }} />}
    {databaseOperation && <DatabaseOperationDialog connectionId={databaseOperation.connectionId} action={databaseOperation.action} database={databaseOperation.database} onClose={() => setDatabaseOperation(null)} onComplete={(action, database) => { setDatabaseOperation(null); setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", databaseOperation.connectionId] }); if (action === "drop") toast.success(`已删除数据库“${database}”`); }} />}
    {tableOperation && <TableDesignDialog connectionId={tableOperation.connectionId} engine={tableOperation.engine} schema={tableOperation.schema} action={tableOperation.action} database={tableOperation.database} table={tableOperation.table} copyData={tableOperation.copyData} onClose={() => setTableOperation(null)} onComplete={() => { setTableOperation(null); setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", tableOperation.connectionId] }); }} />}
    {fileOperation && <DatabaseFileTaskDialog key={`${fileOperation.kind}:${fileOperation.connectionId}:${fileOperation.database}:${fileOperation.kind === "export" ? `${fileOperation.schema ?? ""}:${fileOperation.table ?? ""}` : ""}`} operation={fileOperation} onClose={() => setFileOperation(null)} onFinished={(frame) => { if (fileOperation.kind === "import" && (frame.outcome === "completed" || frame.statementsCompleted > 0)) { setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", fileOperation.connectionId] }); } }} />}
    <ConfirmDialog open={closingConnection !== null} title="关闭连接" description={`将关闭“${closingConnection?.config.name ?? ""}”及其所有查询会话，并停止正在执行的任务。未提交的事务数据随连接结束回滚；已提交操作、DDL 和非事务表操作无法撤销。`} confirmLabel="关闭连接" confirmVariant="primary" pending={pending} onOpenChange={(open) => { if (!open) setClosingConnection(null); }} onConfirm={async () => { if (!closingConnection) return; const id = closingConnection.id; await protection.request(["/database"], () => run(async () => { await databaseData(commands.closeDatabaseConnection(id)); client.removeQueries({queryKey:["connection-databases",id]}); setClosingConnection(null); })); }} />
    <ConfirmDialog open={deleting !== null} title="删除连接" description={`将删除“${deleting?.config.name ?? ""}”的本地配置与已保存凭据，并关闭活动连接；未提交的事务数据会回滚，已提交操作、DDL 和非事务表操作无法撤销。数据库服务器上的数据会保留。`} pending={pending} onOpenChange={(open) => { if (!open) setDeleting(null); }} onConfirm={async () => { if (!deleting) return; await protection.request(["/database"], () => run(async () => { await databaseData(commands.deleteDatabaseConnection(deleting.id)); client.removeQueries({ queryKey: ["connection-databases", deleting.id] }); setDeleting(null); setSelectedId(null); })); }} />
    {active && rightSlot && queryStatus.right && createPortal(<span>{queryStatus.right}</span>, rightSlot)}
    {active && slot && createPortal(<span>{queryStatus.left || (selected ? `${selected.config.name} · ${states[selected.state]}` : `${query.data?.length ?? 0} 个连接`)}</span>, slot)}
  </section>;
}
