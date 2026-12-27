import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { ConnectionOverview } from "./ConnectionOverview";
import { useDatabaseNotice } from "./use-database-notice";
import { LoaderCircle } from "lucide-react";
import { filterConnectionDatabases } from "./database-filter";
import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createPortal } from "react-dom";
import { useLocation } from "react-router-dom";
import { toast } from "sonner";

import { useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { readPageMetadata, usePageMetadata, useWorkspaceActivity, useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { ConfirmDialog, ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../../components/ui";
import { commands, type DatabaseConnectionState, type DatabaseConnectionView, type DatabaseViewHandoff } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";
import { ConnectionDialog } from "./ConnectionDialog";
import { ObjectDefinitionDialog } from "./ObjectDefinitionDialog";
import { objectLabels, objectSql } from "./object-sql";
import { ObjectBrowser, type ObjectTarget } from "./ObjectBrowser";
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
  const visible = useWorkspaceActivity();
  const [position] = useState(() => readPageMetadata<DatabaseViewHandoff | null>("/database", "position", null));
  const [tree, setTree] = useState(position?.tree ?? null);
  const [file, setFile] = useState(position?.file ?? null);
  const query = useQuery({ queryKey: ["database-connections"], queryFn: () => databaseData(commands.listDatabaseConnections()), refetchInterval: visible ? 2000 : false, enabled: visible, retry: false });
  useEffect(() => {
    if (!isTauri()) return;
    const subscription = listen("database-connections-imported", () => {
      void client.invalidateQueries({ queryKey: ["database-connections"] });
    });
    void subscription.catch(() => undefined);
    return () => {
      void subscription.then(unlisten => unlisten()).catch(() => undefined);
    };
  }, [client]);
  useDatabaseNotice(query.error ? databaseError(query.error) : "");
  const [overviewActive, setOverviewActive] = useState(true);
  const [selectedId, setSelectedId] = useState(position?.connectionId ?? null);
  const [selectedDatabase, setSelectedDatabase] = useState<{ connectionId: string; database: string } | null>(() =>
    position?.connectionId && position.database !== null ? { connectionId: position.connectionId, database: position.database } : null);
  const selected = query.data?.find((connection) => connection.id === selectedId) ?? null;
  const [dialog, setDialog] = useState<{ connection: DatabaseConnectionView | null } | null>(null);
  const [closingConnection, setClosingConnection] = useState<DatabaseConnectionView | null>(null);
  const [deleting, setDeleting] = useState<DatabaseConnectionView | null>(null);
  const [pending, setPending] = useState(false);
  const [databaseOperation, setDatabaseOperation] = useState<{ connectionId: string; action: "create" | "alter" | "drop"; database: string | undefined } | null>(null);
  const [tableOperation, setTableOperation] = useState<{ connectionId: string; engine: DatabaseConnectionView["config"]["engine"]; action: TableAction; database: string; table: string | null; copyData: boolean; schema: string | null } | null>(null);
  const [createMongoDatabase, setCreateMongoDatabase] = useState<string | null>(null);
  const [fileOperation, setFileOperation] = useState<DatabaseFileOperation | null>(() => {
    if (!file) return null;
    const { connectionId, database, table, schema } = file;
    return file.export ? { kind: "export", connectionId, database, table, schema } : { kind: "import", connectionId, database };
  });
  const [objectDialog, setObjectDialog] = useState<{ target: ObjectTarget; preview: boolean } | null>(null);
  const [dropObject, setDropObject] = useState<ObjectTarget | null>(null);
  const [mongoObject, setMongoObject] = useState<ObjectTarget | null>(null);
  const [objectRevision, setObjectRevision] = useState(0);
  const workspace = useRef<QueryWorkspaceHandle>(null);
  const [queryStatus, setQueryStatus] = useState({ left: "", right: "" });
  const updateQueryStatus = useCallback((left: string, right: string) => { setQueryStatus((current) => current.left === left && current.right === right ? current : { left, right }); }, []);
  const statusTargets = useStatusBarTargets("/database");
  const slot = statusTargets?.left;
  const rightSlot = statusTargets?.right;
  const databases = useQuery({ queryKey: ["connection-databases", selectedId], queryFn: () => databaseData(commands.listConnectionDatabases(selectedId ?? "")), enabled: visible && selected?.state === "connected", staleTime: 60_000, gcTime: 60_000, retry: false });
  const visibleDatabases = selected ? filterConnectionDatabases(selected.config, databases.data ?? []) : [];
  async function refresh() { await client.invalidateQueries({ queryKey: ["database-connections"] }); }
  async function run(action: () => Promise<unknown>) {
    setPending(true);
    try { await action(); } catch (error) { toast.error(databaseError(error)); }
    finally { setPending(false); await refresh(); }
  }
  function openCommandLine(connectionId: string, database: string | null) {
    setSelectedId(connectionId); setSelectedDatabase(null); setCreateMongoDatabase(null); setMongoObject(null);
    workspace.current?.openCommandLine(connectionId, database);
  }
  function objectChanged(connectionId: string) {
    setObjectRevision((revision) => revision + 1);
    void client.invalidateQueries({ queryKey: ["connection-databases", connectionId] });
  }
  function manageObject(action: "create" | "open" | "drop", target: ObjectTarget) {
    const engine = query.data?.find((value) => value.id === target.connectionId)?.config.engine;
    if (!engine) return;
    setSelectedId(target.connectionId);
    setSelectedDatabase({ connectionId: target.connectionId, database: target.database });
    if (action === "drop") setDropObject(target);
    else if (action === "open" && (target.kind === "views" || target.kind === "collections")) {
      if (engine === "mongoDb") setMongoObject(target);
      else workspace.current?.open(target.database, target.name ?? undefined, target.schema ?? undefined, target.connectionId, true);
    } else if (action === "open" && target.kind === "indexes") {
      const table = target.details[1];
      if (!table) { toast.warning("无法识别索引所属的表，请刷新对象树后重试。"); return; }
      workspace.current?.openDesign(target.connectionId, target.database, table, target.schema ?? undefined, "indexes");
    } else setObjectDialog({ target, preview: action === "open" });
  }
  async function executeObject(target: ObjectTarget, sql: string) {
    if (!workspace.current) throw new Error("数据库工作区尚未就绪");
    await workspace.current.executeStatement(target.connectionId, target.database, sql);
  }
  const nativeWorkspace = selected?.state === "connected" && (selected.config.engine === "redis" && selectedDatabase?.connectionId === selected.id || selected.config.engine === "mongoDb" && (mongoObject?.connectionId === selected.id && mongoObject.database === selectedDatabase?.database || createMongoDatabase === selected.id));
  useWorkspaceLease("/database", pending, "pending");
  useWorkspaceTabLease("/database", !!(dialog || closingConnection || deleting || databaseOperation || tableOperation ||
    createMongoDatabase || objectDialog || dropObject), "dirty");
  useWorkspaceTabLease("/database", nativeWorkspace);
  usePageMetadata<DatabaseViewHandoff>("/database", "position", {
    connectionId: selectedId,
    database: selectedDatabase?.connectionId === selectedId ? selectedDatabase.database : null,
    tree, file,
  });
  useEffect(() => {
    if (selectedId && query.isSuccess && !query.isPlaceholderData && !selected) {
      setSelectedId(null);
      setSelectedDatabase(null);
      setMongoObject(null);
    }
  }, [selectedId, selected, query.isSuccess, query.isPlaceholderData]);
  const connectionsOverview = <ConnectionOverview connections={query.data ?? []} selectedId={selectedId} pending={pending}
    onRefresh={() => { void refresh(); }} onSelect={(connection) => { setSelectedId(connection.id); setSelectedDatabase(null); }} onCreate={() => setDialog({ connection: null })}
    onConnect={(connection) => { setSelectedId(connection.id); void run(() => databaseData(commands.connectDatabase(connection.id))); }}
    onEdit={(connection) => { void protection.request(["/database"], () => setDialog({ connection })); }} onDelete={setDeleting}
    onCommandLine={(connection) => openCommandLine(connection.id, null)} />;
  return <section className="database-page split-pane-page" aria-label="数据库连接管理">
    <ResizablePanelGroup orientation="horizontal" className="database-page__layout">
    <ResizablePanel id="database-navigation" defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size" className="database-page__sidebar-panel">
    <aside className="database-page__sidebar" aria-label="连接与对象">
      {query.isPending && <span className="loading-state database-loading-overlay" role="status" aria-label="正在读取连接"><LoaderCircle className="is-spinning" size={18} /></span>}
      <ObjectBrowser initial={position?.tree} onPosition={setTree} overviewActive={overviewActive && !nativeWorkspace} onOverview={() => { setSelectedDatabase(null); setCreateMongoDatabase(null); setMongoObject(null); workspace.current?.showOverview(); }} onObject={manageObject} revision={objectRevision} connections={query.data ?? []} selectedConnectionId={selectedId} active={visible} pending={pending}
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
        onCommandLine={(connectionId, database) => { setSelectedId(connectionId); openCommandLine(connectionId, database === undefined ? (selectedDatabase?.connectionId === connectionId ? selectedDatabase.database : null) : database); }}
        onRunSqlFile={(connectionId, database) => setFileOperation({ kind: "import", connectionId, database })}
        onExport={(connectionId, database, table, schema) => setFileOperation({ kind: "export", connectionId, database, table: table ?? null, schema: schema ?? null })}
      />
    </aside>
    </ResizablePanel>
    <ResizableHandle aria-label="调整数据库导航宽度" />
    <ResizablePanel id="database-workspace" minSize="320px" className="database-page__workspace-panel">
    <div className="database-page__content">
      <div className="database-page__sql-workspace" hidden={nativeWorkspace}><QueryWorkspace onOverviewChange={setOverviewActive} emptyContent={connectionsOverview} ref={workspace} connections={query.data ?? []} selectedConnectionId={selectedId} active={visible && !nativeWorkspace} onStatus={updateQueryStatus} onTableChanged={(connectionId) => { setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", connectionId] }); }} /></div>
      {nativeWorkspace && selected?.state === "connected" && selected.config.engine === "redis" && <RedisWorkbench key={selected.id + ":" + (selectedDatabase?.connectionId === selected.id ? selectedDatabase.database : "")} connectionId={selected.id} databases={visibleDatabases} initialDatabase={selectedDatabase?.connectionId === selected.id ? Number(selectedDatabase.database) : selected.config.redisDatabase ?? null} onStatus={updateQueryStatus} />}
      {nativeWorkspace && selected?.state === "connected" && selected.config.engine === "mongoDb" && <MongoWorkbench key={selected.id + ":" + (selectedDatabase?.connectionId === selected.id ? selectedDatabase.database : "") + ":" + objectRevision} initialCollection={mongoObject?.connectionId === selected.id && mongoObject.database === selectedDatabase?.database ? mongoObject.name : null} readOnly={mongoObject?.connectionId === selected.id && mongoObject.database === selectedDatabase?.database && mongoObject.kind === "views"} onObjectsChanged={() => objectChanged(selected.id)} connectionId={selected.id} databases={visibleDatabases} initialDatabase={selectedDatabase?.connectionId === selected.id ? selectedDatabase.database : selected.config.mongoDatabase ?? null} createDatabaseOpen={createMongoDatabase === selected.id} onCreateDatabaseOpenChange={(open) => setCreateMongoDatabase(open ? selected.id : null)} onDatabaseCreated={() => { void client.invalidateQueries({ queryKey: ["connection-databases", selected.id] }); }} onStatus={updateQueryStatus} />}
    </div>
    </ResizablePanel>
    </ResizablePanelGroup>
    {objectDialog && <ObjectDefinitionDialog target={objectDialog.target} engine={query.data?.find((value) => value.id === objectDialog.target.connectionId)?.config.engine ?? "mySql"} preview={objectDialog.preview} execute={(sql) => executeObject(objectDialog.target, sql)} onClose={() => setObjectDialog(null)} onComplete={() => { if (query.data?.find((value) => value.id === objectDialog.target.connectionId)?.config.engine === "mongoDb") objectChanged(objectDialog.target.connectionId); setObjectDialog(null); }} />}
    <ConfirmDialog open={dropObject !== null} title={`删除${dropObject ? objectLabels[dropObject.kind] : "对象"}`} description={`将删除“${dropObject?.database}.${dropObject?.name}”。此操作不能撤销。`} confirmLabel="删除" pending={pending} onOpenChange={(open) => { if (!open && !pending) setDropObject(null); }} onConfirm={async () => {
      if (!dropObject || pending) return;
      const target = dropObject, engine = query.data?.find((value) => value.id === target.connectionId)?.config.engine;
      if (!engine) return;
      setPending(true);
      try {
        if (engine === "mongoDb") await databaseData(commands.mutateMongoCollection({ connectionId: target.connectionId, database: target.database, collection: target.name ?? "", action: target.kind === "functions" ? "dropFunction" : "drop" }));
        else await executeObject(target, objectSql(engine, target, true));
        if (mongoObject?.name === target.name && mongoObject.database === target.database && mongoObject.connectionId === target.connectionId) setMongoObject(null);
        if (engine === "mongoDb") objectChanged(target.connectionId);
        toast.success(`${objectLabels[target.kind]}已删除`); setDropObject(null);
      } catch (error) { toast.error(databaseError(error)); }
      finally { setPending(false); }
    }} />
    {dialog && <ConnectionDialog connection={dialog.connection} onClose={() => setDialog(null)} onSaved={() => { void refresh(); void client.invalidateQueries({ queryKey: ["connection-databases"] }); }} />}
    {databaseOperation && <DatabaseOperationDialog connectionId={databaseOperation.connectionId} action={databaseOperation.action} database={databaseOperation.database} onClose={() => setDatabaseOperation(null)} onComplete={(action, database) => { setDatabaseOperation(null); setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", databaseOperation.connectionId] }); if (action === "drop") toast.success(`已删除数据库“${database}”`); }} />}
    {tableOperation && <TableDesignDialog connectionId={tableOperation.connectionId} engine={tableOperation.engine} schema={tableOperation.schema} action={tableOperation.action} database={tableOperation.database} table={tableOperation.table} copyData={tableOperation.copyData} onClose={() => setTableOperation(null)} onComplete={() => { setTableOperation(null); setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", tableOperation.connectionId] }); }} />}
    {fileOperation && <DatabaseFileTaskDialog key={`${fileOperation.kind}:${fileOperation.connectionId}:${fileOperation.database}:${fileOperation.kind === "export" ? `${fileOperation.schema ?? ""}:${fileOperation.table ?? ""}` : ""}`} operation={fileOperation} position={file} onPosition={setFile} onClose={() => { setFileOperation(null); setFile(null); }} onFinished={(frame) => { if (fileOperation.kind === "import" && (frame.outcome === "completed" || frame.statementsCompleted > 0)) { setObjectRevision((revision) => revision + 1); void client.invalidateQueries({ queryKey: ["connection-databases", fileOperation.connectionId] }); } }} />}
    <ConfirmDialog open={closingConnection !== null} title="关闭连接" description={`将关闭“${closingConnection?.config.name ?? ""}”及其所有查询会话，并停止正在执行的任务。未提交的事务数据随连接结束回滚；已提交操作、DDL 和非事务表操作无法撤销。`} confirmLabel="关闭连接" confirmVariant="primary" pending={pending} onOpenChange={(open) => { if (!open) setClosingConnection(null); }} onConfirm={async () => { if (!closingConnection) return; const id = closingConnection.id; await protection.request(["/database"], () => run(async () => { await databaseData(commands.closeDatabaseConnection(id)); client.removeQueries({queryKey:["connection-databases",id]}); setClosingConnection(null); })); }} />
    <ConfirmDialog open={deleting !== null} title="删除连接" description={`将删除“${deleting?.config.name ?? ""}”的本地配置与已保存凭据，并关闭活动连接；未提交的事务数据会回滚，已提交操作、DDL 和非事务表操作无法撤销。数据库服务器上的数据会保留。`} pending={pending} onOpenChange={(open) => { if (!open) setDeleting(null); }} onConfirm={async () => { if (!deleting) return; await protection.request(["/database"], () => run(async () => { await databaseData(commands.deleteDatabaseConnection(deleting.id)); client.removeQueries({ queryKey: ["connection-databases", deleting.id] }); setDeleting(null); setSelectedId(null); })); }} />
    {active && rightSlot && queryStatus.right && createPortal(<span>{queryStatus.right}</span>, rightSlot)}
    {active && slot && createPortal(<span>{queryStatus.left || (selected ? `${selected.config.name} · ${states[selected.state]}` : `${query.data?.length ?? 0} 个连接`)}</span>, slot)}
  </section>;
}
