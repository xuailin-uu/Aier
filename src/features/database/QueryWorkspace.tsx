import { useEditorPanes } from "../../components/editors/EditorPanes";
import { useWorkspaceLease } from "../../lib/workspace-resources";
import { forwardRef, lazy, Suspense, useEffect, useImperativeHandle, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { Tabs } from "radix-ui";
import { ChevronDown, FileCode2, LoaderCircle, Play, WandSparkles, Redo2, Search, Square, Table2, TerminalSquare, Undo2, X } from "lucide-react";
import { toast } from "sonner";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup, ConfirmDialog, CopyButton, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import type { TextCodeEditorHandle, TextEditorMetrics } from "../../components/editors/TextCodeEditor";
import { commands, type DatabaseConnectionView, type DatabaseQueryFrame, type DatabaseSessionView, type DatabaseTransactionStatus, type DatabaseTransactionAction } from "../../lib/ipc/bindings";
import { databaseData, databaseError, databaseErrorCode } from "./api";
import { closeQueryHandle, isClosedQuerySession, queryRejectedBeforeExecution, releaseQuerySession, saveOutcomeIsUncertain } from "./query-lifecycle";
import { QueryResults } from "./query-results";
import { TableDataView } from "./TableDataView";
import { TableDrafts, type TableRowIdentity } from "./table-drafts";
import { useProtectWorkspace, useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { showSaveSuccessToast } from "../../components/ui/Sonner";
import { QueryResultsView } from "./QueryResultsView";
import { TableDesignDialog, type TableDesignCategory, type TableDesignState } from "./TableDesignDialog";

import { formatSql } from "./format-sql";
import { DatabaseCommandLine } from "./DatabaseCommandLine";

const SqlEditor = lazy(() => import("../../components/editors/TextCodeEditor").then((module) => ({ default: module.TextCodeEditor })));
type Tab = { history?: { undo: boolean; redo: boolean }; searchOpen?: boolean; id: string; title: string; connectionId: string; database: string | null; schema: string | null; sql: string; table: string | null; offset: number; pageSize: number; view?: boolean; objectStatement?: boolean };
type CommandLineTab = { id: string; title: string; connectionId: string; database: string | null; commandLine: true };
type DesignTab = { id: string; title: string; connectionId: string; database: string; schema: string | null; table: string; category: TableDesignCategory; engine: DatabaseConnectionView["config"]["engine"] };
type Handle = { sessionId: string | null; taskId: string | null; generation: number; stopping: boolean; cancelRequested: boolean; opened: Promise<DatabaseSessionView> | null; submitted: Promise<string> | null; streamRejected: boolean; finish: () => void };
export type QueryWorkspaceHandle = { showOverview: () => void; openCommandLine: (connectionId: string, database: string | null) => void; open: (database?: string, table?: string, schema?: string, connectionIdOverride?: string, view?: boolean) => void; executeStatement: (connectionId: string, database: string, sql: string) => Promise<void>; openDesign: (connectionId: string, database: string, table: string, schema?: string, category?: TableDesignCategory) => void };
type TableOperation = { type: "browse" } | { type: "save" } | { type: "preview"; identity: TableRowIdentity; column: string };
type Props = { onOverviewChange: (overview: boolean) => void; emptyContent: ReactNode; connections: DatabaseConnectionView[]; selectedConnectionId: string | null; active: boolean; onStatus: (left: string, right: string) => void; onTableChanged: (connectionId: string) => void };

function releaseSession(id: string) {
  return databaseData(commands.closeDatabaseSession(id));
}

export const QueryWorkspace = forwardRef<QueryWorkspaceHandle, Props>(function QueryWorkspace({ onOverviewChange, emptyContent, connections, selectedConnectionId, active, onStatus, onTableChanged }, ref) {
  const client = useQueryClient();
  const statusKey = (id: string) => ["database-session-status", id] as const;
  const [confirmation, setConfirmation] = useState<{ title: string; description: string; label: string; destructive?: boolean; action: () => Promise<void> } | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [commandLineTabs, setCommandLineTabs] = useState<CommandLineTab[]>([]);
  const commandLineTabsRef = useRef(commandLineTabs); commandLineTabsRef.current = commandLineTabs;
  const editor = useRef<TextCodeEditorHandle>(null);
  const formatter = useRef<AbortController | null>(null);
  const [formatting, setFormatting] = useState(false);
  const tabsHeader = useRef<HTMLDivElement>(null);
  const [tabGeometry, setTabGeometry] = useState({ width: 0, minWidth: 0, moreWidth: 0, gap: 0 });
  useEffect(() => {
    const header = tabsHeader.current;
    if (!header) return;
    const measure = () => {
      const css = getComputedStyle(header);
      setTabGeometry({ width: header.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight),
        minWidth: parseFloat(css.getPropertyValue("--database-tab-min-width")),
        moreWidth: parseFloat(css.getPropertyValue("--database-tabs-more-width")), gap: parseFloat(css.columnGap) });
    };
    const observer = new ResizeObserver(measure); observer.observe(header); measure();
    return () => observer.disconnect();
  }, []);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [designTabs, setDesignTabs] = useState<DesignTab[]>([]);
  useWorkspaceLease("/database", tabs.length > 0 || designTabs.length > 0 || commandLineTabs.length > 0);
  const designTabsRef = useRef(designTabs); designTabsRef.current = designTabs;
  const designStates = useRef(new Map<string, TableDesignState>());
  const tabsRef = useRef(tabs); tabsRef.current = tabs;
  const [selected, setSelected] = useState<string | null>(null);
  const selectedRef = useRef(selected); selectedRef.current = selected;
  const [version, setVersion] = useState(0);
  const [metrics, setMetrics] = useState<TextEditorMetrics | null>(null);
  const drafts = useRef(new TableDrafts());
  const results = useRef(new QueryResults(undefined, (id) => drafts.current.isDirty(id)));
  const protection = useWorkspaceProtection();
  const cellEditing = useRef(false);
  const handles = useRef(new Map<string, Handle>());
  const lifecycle = useRef(0);
  const mounted = useRef(false);
  const nextTitle = useRef(1);
  const tab = tabs.find((value) => value.id === selected) ?? null;
  const editorHistory = tab?.history ?? { undo: false, redo: false };
  const searchOpen = !!tab?.searchOpen;
  const sqlPanes = useEditorPanes(tabs.filter(item => !item.table).map(item => item.id), tab && !tab.table ? tab.id : "", setSelected);
  const commandLineTab = commandLineTabs.find((value) => value.id === selected);
  const designTab = designTabs.find((value) => value.id === selected);
  const connection = connections.find((value) => value.id === tab?.connectionId);
  const data = tab ? results.current.entries.get(tab.id) : undefined;
  const currentHandle = tab ? handles.current.get(tab.id) : undefined;
  const transactionQuery = useQuery({ queryKey: statusKey(tab?.id ?? ""), queryFn: async () => {
    const id = tab?.id ?? "", handle = handles.current.get(id), busy = results.current.entries.get(id)?.busy;
    const changed = () => handles.current.get(id) !== handle || busy || results.current.entries.get(id)?.busy;
    try {
      const status = await databaseData(commands.getDatabaseSessionStatus(handle?.sessionId ?? ""));
      return changed() ? client.getQueryData<DatabaseTransactionStatus>(statusKey(id)) ?? status : status;
    } catch (error) {
      const cached = client.getQueryData<DatabaseTransactionStatus>(statusKey(id));
      if (changed() && cached) return cached;
      if (handle && isClosedQuerySession(error)) {
        handle.sessionId = null; handle.opened = null;
        return { mode: cached?.mode ?? "autoCommit", state: "closed" } satisfies DatabaseTransactionStatus;
      }
      throw error;
    }
  }, enabled: active && !!currentHandle?.sessionId && connection?.state === "connected", refetchInterval: active && !!currentHandle?.sessionId ? 2000 : false, retry: false, gcTime: Infinity });
  const transaction = transactionQuery.data;
  const transactionActive = transaction?.state === "active" && connection?.state === "connected";
  const transactionLabel = connection?.state !== "connected" && transaction?.state === "active" ? "连接不可用 · 事务已失效或状态未知" : transactionQuery.error ? "会话已失效，请重新运行" : transaction ? `${transaction.mode === "manual" ? "手动事务" : "自动提交"} · ${{connecting:"连接中",idle:"无活动事务",active:"事务进行中",closed:"会话已关闭",unknown:"服务器状态未知"}[transaction.state]}` : "自动提交 · 未建立会话";
  const pending = currentHandle !== undefined && (data?.busy === true || currentHandle.stopping);
  const databases = useQuery({ queryKey: ["connection-databases", tab?.connectionId], queryFn: () => databaseData(commands.listConnectionDatabases(tab?.connectionId ?? "")), enabled: active && connection?.state === "connected", staleTime: 60_000, gcTime: 60_000, retry: false });

  const repaint = () => { if (mounted.current) setVersion((value) => value + 1); };
  useProtectWorkspace("/database", () => {
    const transactionOpen = tabsRef.current.some((item) => client.getQueryData<DatabaseTransactionStatus>(statusKey(item.id))?.state === "active");
    const busy = [...results.current.entries.values()].some((item) => item.busy);
    const designDirty = [...designStates.current.values()].filter((state) => state.dirty).length;
    const designBusy = [...designStates.current.values()].some((state) => state.busy);
    if (!designDirty && !designBusy && !drafts.current.count() && !cellEditing.current && !transactionOpen && !busy) return null;
    return { preserveOnNavigate: true, description: `数据库有 ${drafts.current.count()} 行数据、${designDirty} 个表设计未保存修改${cellEditing.current ? "及未应用的单元格编辑" : ""}。关闭数据库页面或连接会结束会话并回滚未提交事务，已提交操作不能撤销。`, discard: async () => {
      if ([...designStates.current.values()].some((state) => state.busy)) throw new Error("表设计操作正在进行，请等待完成后再关闭。");
      designStates.current.clear(); designTabsRef.current = []; setDesignTabs([]);
      for (const handle of handles.current.values()) {
        handle.cancelRequested = true;
        await releaseQuerySession(handle, releaseSession);
        handle.finish();
      }
      handles.current.clear(); drafts.current.clear(); cellEditing.current = false; results.current.clear(); repaint();
    } };
  });
  function commitTabs(next: Tab[]) { tabsRef.current = next; setTabs(next); }
  function open(database?: string, table?: string, schema?: string, connectionIdOverride?: string, view = false) {
    const connectionId = connectionIdOverride ?? selectedConnectionId ?? connections[0]?.id;
    if (!connectionId) { toast.warning("请先新建连接。"); return; }
    const engine = connections.find((value) => value.id === connectionId)?.config.engine;
    const quote = (value: string) => engine === "postgresql" ? `"${value.replaceAll('"', '""')}"` : `\`${value.replaceAll("`", "``")}\``;
    const target = table && database ? engine === "postgresql" && schema ? `${quote(schema)}.${quote(table)}` : `${quote(database)}.${quote(table)}` : null;
    const item: Tab = { id: crypto.randomUUID(), title: table ?? `查询 ${nextTitle.current++}`, connectionId, database: database ?? null, schema: schema ?? null, table: table ?? null, view, offset: 0, pageSize: 200, sql: target ? `SELECT * FROM ${target} LIMIT 200;` : "SELECT 1;" };
    commitTabs([...tabsRef.current, item]); setSelected(item.id); setMetrics(null);
  }
  function openCommandLine(connectionId: string, database: string | null) {
    const connection = connections.find((value) => value.id === connectionId);
    if (!connection) return;
    if (commandLineTabsRef.current.length >= 8) { toast.warning("数据库命令行最多同时打开 8 个标签，请先关闭已有标签。"); return; }
    const item: CommandLineTab = { id: crypto.randomUUID(), title: `${connection.config.name} · 命令行${database ? ` · ${database}` : ""}`, connectionId, database, commandLine: true };
    const next = [...commandLineTabsRef.current, item]; commandLineTabsRef.current = next; setCommandLineTabs(next);
    setSelected(item.id); setMetrics(null);
  }
  function openDesign(connectionId: string, database: string, table: string, schema?: string, category: TableDesignCategory = "columns") {
    const existing = designTabsRef.current.find((item) => item.connectionId === connectionId && item.database === database && item.table === table && item.schema === (schema ?? null));
    if (existing) {
      const next = designTabsRef.current.map((item) => item.id === existing.id ? { ...item, category } : item);
      designTabsRef.current = next; setDesignTabs(next); setSelected(existing.id); setMetrics(null); return;
    }
    const target = connections.find((item) => item.id === connectionId);
    if (!target || target.state !== "connected") { toast.warning("请先连接所选数据库服务器。"); return; }
    const item: DesignTab = { id: crypto.randomUUID(), title: `设计 · ${table}`, connectionId, database, table, schema: schema ?? null, category, engine: target.config.engine };
    const next = [...designTabsRef.current, item]; designTabsRef.current = next; setDesignTabs(next);
    setSelected(item.id); setMetrics(null);
  }
  async function executeStatement(connectionId: string, database: string, sql: string) {
    const item: Tab = { id: crypto.randomUUID(), title: "对象定义", connectionId, database, schema: null, table: null, offset: 0, pageSize: 200, sql, objectStatement: true };
    commitTabs([...tabsRef.current, item]); setSelected(item.id); setMetrics(null);
    await run(item.id, undefined, true);
    if (results.current.entries.get(item.id)?.summary?.outcome !== "completed") throw new Error("对象操作未完成，请检查查询结果后再操作。");
  }
  useImperativeHandle(ref, () => ({ open, openDesign, openCommandLine, executeStatement, showOverview: () => { setSelected(null); setMetrics(null); } }));
  useEffect(() => { onOverviewChange(selected === null); }, [selected, onOverviewChange]);
  useEffect(() => () => { formatter.current?.abort(); }, [selected]);
  async function beautifySql() {
    if (!tab || !connection || !editor.current || formatter.current) return;
    const snapshot = { id: tab.id, sql: tab.sql, connectionId: tab.connectionId, editor: editor.current };
    const controller = new AbortController(); formatter.current = controller; setFormatting(true);
    try {
      const sql = await formatSql({ sql: snapshot.sql, engine: connection.config.engine }, controller.signal);
      if (!mounted.current || selectedRef.current !== snapshot.id || editor.current !== snapshot.editor) return;
      const current = tabsRef.current.find((item) => item.id === snapshot.id);
      if (current?.connectionId !== snapshot.connectionId || !snapshot.editor.replaceDocument(sql, snapshot.sql)) toast.info("SQL 已变化，请重新美化");
    } catch (error) { if (mounted.current && !controller.signal.aborted) toast.warning(error instanceof Error ? error.message : "SQL 美化失败，请重试"); }
    finally { if (formatter.current === controller) { formatter.current = null; if (mounted.current) setFormatting(false); } }
  }
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false; lifecycle.current += 1;
      for (const handle of handles.current.values()) if (handle.sessionId) void releaseSession(handle.sessionId).catch((error: unknown) => toast.error(databaseError(error)));
      for (const item of tabsRef.current) client.removeQueries({ queryKey: statusKey(item.id) });
      for (const handle of handles.current.values()) handle.finish();
      handles.current.clear(); drafts.current.clear(); results.current.clear();
    };
  }, []);
  useEffect(() => {
    const state = connection?.state === "connected" ? "已连接" : connection?.state === "connecting" ? "连接中" : "未连接";
    onStatus(commandLineTab ? `${commandLineTab.title} · 终端` : designTab ? `${connections.find((value) => value.id === designTab.connectionId)?.config.name ?? "连接已移除"} · ${designTab.database}.${designTab.table} · 设计表` : tab ? `${connection?.config.name ?? "连接已移除"} · ${state} · ${transactionLabel}${data?.message ? ` · ${data.message}` : ""}` : "", metrics && tab ? `行 ${metrics.row}，列 ${metrics.column} · 选中 ${metrics.selectionLength} · UTF-8` : "");
  }, [version, data?.message, metrics, tab?.id, connection?.config.name, connection?.state, transactionLabel, designTab, commandLineTab, connections, onStatus]);

  function patchTab(id: string, patch: Partial<Tab>) { commitTabs(tabsRef.current.map((item) => item.id === id ? { ...item, ...patch } : item)); }
  async function changeTarget(patch: Partial<Tab>) {
    if (!tab || pending) return;
    const handle = handles.current.get(tab.id);
    if (handle) await releaseQuerySession(handle, releaseSession);
    handles.current.delete(tab.id); results.current.remove(tab.id); client.setQueryData(statusKey(tab.id), {mode:"autoCommit",state:"closed"} satisfies DatabaseTransactionStatus); patchTab(tab.id, patch); repaint();
  }
  async function run(id: string, action?: DatabaseTransactionAction, allowImplicitCommit = false, expectedSql?: string, operation?: TableOperation, selectedSql?: string) {
    const item = tabsRef.current.find((value) => value.id === id);
    if (item && expectedSql !== undefined && item.sql !== expectedSql) { toast.warning("SQL 已变化，请重新运行并确认。"); return; }
    if (!item || results.current.entries.get(id)?.busy || handles.current.get(id)?.stopping) return;
    const previousStatus = client.getQueryData<DatabaseTransactionStatus>(statusKey(id));
    if ((action === "commit" || action === "rollback") && !handles.current.get(id)?.sessionId) {
      client.setQueryData(statusKey(id), { mode: previousStatus?.mode ?? "autoCommit", state: "closed" } satisfies DatabaseTransactionStatus);
      toast.warning("原事务会话已关闭，无法在新会话中提交或回滚原事务。"); repaint(); return;
    }
    if (!action && operation?.type !== "browse" && previousStatus?.mode === "manual" && !handles.current.get(id)?.sessionId) { toast.warning("手动事务会话已结束，请先重建会话；原事务不会恢复。"); return; }
    if (!connections.some((value) => value.id === item.connectionId && value.state === "connected")) { toast.warning("请先连接所选数据库服务器。"); return; }
    const sql = selectedSql ?? item.sql;
    if (!action && !operation && !sql.trim()) return;
    if (new TextEncoder().encode(sql).length > 1024 * 1024) { toast.warning("SQL 不能超过 1 MiB。"); return; }
    const generation = (handles.current.get(id)?.generation ?? 0) + 1;
    let finish = () => {};
    const finished = new Promise<void>((resolve) => { finish = resolve; });
    const handle: Handle = { sessionId: handles.current.get(id)?.sessionId ?? null, taskId: null, generation, stopping: false, cancelRequested: false, opened: null, submitted: null, streamRejected: false, finish };
    handles.current.set(id, handle); results.current.begin(id, generation, !!action && !!item.table || operation?.type === "save" || operation?.type === "preview" || operation?.type === "browse"); repaint();
    const phase = lifecycle.current;
    const valid = () => mounted.current && phase === lifecycle.current && handles.current.get(id) === handle;
    try {
      if (!handle.sessionId) {
        for (const [otherId, other] of handles.current) {
          if ([...handles.current.values()].filter((value) => value.sessionId || value.opened && !value.cancelRequested).length < 8) break;
          if (otherId === id || !other.sessionId || results.current.entries.get(otherId)?.busy || other.stopping) continue;
          other.stopping = true;
          try {
            const status = await databaseData(commands.getDatabaseSessionStatus(other.sessionId));
            if (status.mode !== "autoCommit" || status.state !== "idle") continue;
            await releaseSession(other.sessionId); other.sessionId = null; other.opened = null;
            client.setQueryData(statusKey(otherId), { mode: "autoCommit", state: "closed" } satisfies DatabaseTransactionStatus);
          } catch (error) {
            if (!isClosedQuerySession(error)) throw error;
            other.sessionId = null; other.opened = null;
            client.setQueryData(statusKey(otherId), { mode: "autoCommit", state: "closed" } satisfies DatabaseTransactionStatus);
          } finally { other.stopping = false; }

        }
      }
      handle.opened = handle.sessionId ? databaseData(commands.getDatabaseSessionStatus(handle.sessionId)).then((status) => { if (valid()) client.setQueryData(statusKey(id), status); return { id: handle.sessionId ?? "", connectionId: item.connectionId, tabId: id, database: item.database }; }).catch((error: unknown) => {
        if (!isClosedQuerySession(error)) throw error;
        handle.sessionId = null;
        if (previousStatus?.mode === "manual" || action === "commit" || action === "rollback") throw error;
        if (valid()) client.setQueryData(statusKey(id), { mode: "autoCommit", state: "connecting" } satisfies DatabaseTransactionStatus);
        return databaseData(commands.openDatabaseSession({ connectionId: item.connectionId, tabId: id, database: item.database }));
      }) : databaseData(commands.openDatabaseSession({ connectionId: item.connectionId, tabId: id, database: item.database }));
      const wasNew = handle.sessionId === null;
      const session = await handle.opened;
      handle.opened = null;
      if (wasNew && valid()) client.setQueryData(statusKey(id), { mode: "autoCommit", state: "connecting" } satisfies DatabaseTransactionStatus);
      handle.sessionId = session.id;
      if (!valid()) { await releaseSession(session.id); return; }
      if (handle.cancelRequested) { await databaseData(commands.closeDatabaseSession(session.id)); handle.stopping = false; handle.sessionId = null; const entry = results.current.entries.get(id); if (entry) { entry.busy = false; entry.message = "查询已停止，会话已释放。"; } if (valid()) client.setQueryData(statusKey(id), {mode: previousStatus?.mode ?? "autoCommit", state: "closed"} satisfies DatabaseTransactionStatus); return; }
      const rejectStream = (message: string) => {
        if (handle.streamRejected) return;
        handle.streamRejected = true; handle.stopping = true; handle.cancelRequested = true;
        toast.warning(message);
        const settle = (closed: boolean) => {
          if (!valid()) return;
          results.current.interrupt(id, generation, message);
          if (operation?.type === "save") drafts.current.markUncertain(id);
          handle.taskId = null; handle.stopping = false; handle.finish();
          client.setQueryData(statusKey(id), { mode: previousStatus?.mode ?? "autoCommit", state: closed ? "closed" : "unknown" } satisfies DatabaseTransactionStatus);
          repaint();
        };
        void releaseQuerySession(handle, releaseSession).then(() => settle(true)).catch((error: unknown) => { settle(false); if (valid()) toast.error(databaseError(error)); });
      };
      const channel = new Channel<DatabaseQueryFrame>();
      channel.onmessage = (frame) => {
        if (!valid() || handle.streamRejected) return;
        handle.taskId = frame.taskId;
        const accepted = results.current.accept(id, generation, frame, selectedRef.current);
        if (accepted === "limit" || accepted === "sequence") {
          rejectStream(accepted === "limit" ? "查询结果达到页面 32 MiB 缓存预算，正在停止。" : "查询结果顺序异常，正在关闭会话。");
          return;
        }
        if (accepted === "stale") return;
        if (frame.payload.type !== "terminal") {
          void databaseData(commands.ackDatabaseQuery(frame.taskId, frame.sequence)).catch((error: unknown) => { if (valid() && results.current.entries.get(id)?.busy) rejectStream(databaseError(error)); });
        } else {
          handle.taskId = null; handle.stopping = false; handle.finish();
          client.setQueryData(statusKey(id), frame.payload.transaction);
          if (frame.payload.outcome === "cancelled") { const entry = results.current.entries.get(id); if (entry) entry.message = "查询已停止，会话已释放。"; }
          if (frame.payload.sessionClosed) { handle.sessionId = null; handle.opened = null; }
          if (frame.payload.error?.code === "database.implicit_commit_confirmation") setConfirmation({title: "确认执行 DDL", description: `连接 ${connection?.config.name ?? item.connectionId}，数据库 ${item.database ?? "未选择"}。DDL 可能隐式提交当前事务；已提交操作、DDL 和非事务表写入无法回滚。是否执行${selectedSql === undefined ? "当前" : "所选"} SQL？`, label: "确认执行", action: () => run(id, undefined, true, item.sql, undefined, selectedSql)});
          else if (frame.payload.error && frame.payload.outcome !== "cancelled") toast.warning(databaseError(frame.payload.error));
          if (operation?.type === "save") {
            if (frame.payload.tableSave) {
              drafts.current.clear(id);
              showSaveSuccessToast(frame.payload.tableSave.committed ? "表数据已保存" : "变更已写入事务，尚未提交");
            } else if (frame.payload.error?.code === "database.execution_unknown") drafts.current.markUncertain(id);
          }
          if (item.objectStatement && frame.payload.outcome === "completed") { onTableChanged(item.connectionId); }
          if (action === "rollback" && frame.payload.outcome === "completed") drafts.current.clear(id);
          if (action && frame.payload.outcome === "completed") toast.success(action === "commit" ? "事务已提交" : action === "rollback" ? "事务已回滚（仅限可回滚事务）" : "事务状态已更新");
        }
        repaint();
      };
      const base = { sessionId: session.id, operationId: crypto.randomUUID() };
      const target = { ...base, database: item.database ?? "", schema: item.schema, table: item.table ?? "" };
      const definition = results.current.entries.get(id)?.table;
      handle.submitted = operation?.type === "browse" ? databaseData(commands.browseDatabaseTable({ ...target, offset: item.offset, pageSize: item.pageSize ?? 200 }, channel))
        : operation?.type === "save" ? databaseData(commands.saveDatabaseTable({ ...target, schemaHash: drafts.current.schemaHash(id) ?? "", changes: drafts.current.changes(id) }, channel))
        : operation?.type === "preview" ? databaseData(commands.previewDatabaseCell({ ...target, schemaHash: definition?.schemaHash ?? "", originalKey: operation.identity.originalKey, originalHash: operation.identity.originalHash, column: operation.column }, channel))
        : action ? databaseData(commands.controlDatabaseTransaction({ ...base, action }, channel))
        : databaseData(commands.startDatabaseQuery({ ...base, sql, timeoutSeconds: 30, allowImplicitCommit }, channel));
      const task = await handle.submitted;
      if (!valid()) { await releaseSession(session.id); return; }
      // Terminal may arrive before the command response. Never revive its task.
      if (results.current.entries.get(id)?.busy) handle.taskId = task;
      if (handle.stopping && handle.sessionId) await databaseData(commands.closeDatabaseSession(handle.sessionId));
      await finished;
    } catch (error) {
      // A delivered terminal frame is authoritative even if the IPC response was lost.
      if (valid() && results.current.entries.get(id)?.summary) return;
      handle.opened = null;
      if (valid() && operation?.type === "save" && saveOutcomeIsUncertain(error)) drafts.current.markUncertain(id);
      if (valid()) results.current.interrupt(id, generation, handle.cancelRequested ? "查询已停止。" : databaseError(error));
      if (valid() && !handle.cancelRequested) toast.error(databaseError(error));
      // A command rejected before enqueue did not touch the transaction.
      // Keeping its owned session prevents a busy global slot from rolling back user changes.
      if (valid() && !handle.cancelRequested && handle.sessionId && queryRejectedBeforeExecution(error)) {
        handle.taskId = null; handle.stopping = false;
        return;
      }
      let closeConfirmed = true;
      if (handle.sessionId) { try { await releaseQuerySession(handle, releaseSession); } catch (closeError) { closeConfirmed = false; toast.error(databaseError(closeError)); } }
      handle.taskId = null; handle.stopping = false;
      if (valid()) client.setQueryData(statusKey(id), {mode: previousStatus?.mode ?? "autoCommit", state: closeConfirmed ? "closed" : "unknown"} satisfies DatabaseTransactionStatus);
    } finally { handle.finish(); if (valid()) repaint(); }
  }
  async function controlTransaction(id: string, action: "commit" | "rollback") {
    const generation = results.current.entries.get(id)?.generation;
    await run(id, action);
    const item = tabsRef.current.find((value) => value.id === id);
    if (item?.table && results.current.entries.get(id)?.generation !== generation && results.current.entries.get(id)?.summary?.outcome === "completed") await run(id, undefined, false, undefined, { type: "browse" });
  }
  async function stop(id: string) {
    const handle = handles.current.get(id); if (!handle || handle.stopping) return;
    handle.stopping = true; handle.cancelRequested = true; repaint();
    try {
      let task = handle.taskId;
      if (!task && handle.submitted) { try { task = await handle.submitted; } catch { /* run() owns the startup failure and closes its session. */ } }
      if (task) await databaseData(commands.cancelDatabaseQuery(task));
      await releaseQuerySession(handle, releaseSession);
      handle.sessionId = null; handle.taskId = null;
      const entry = results.current.entries.get(id);
      handle.stopping = task !== null && entry?.busy === true;
      if (!task && entry) { entry.busy = false; entry.message = "查询已停止，会话已释放。"; }
    } catch (error) {
      handle.stopping = false;
      const reported = results.current.entries.get(id)?.summary?.error;
      if (!reported || reported.code !== databaseErrorCode(error)) toast.error(databaseError(error));
    }
    finally { repaint(); }
  }
  function closeDesign(id: string) {
    if (designStates.current.get(id)?.busy) { toast.warning("表设计操作正在进行，请等待完成后再关闭。"); return; }
    designStates.current.delete(id);
    const remaining = designTabsRef.current.filter((item) => item.id !== id);
    designTabsRef.current = remaining; setDesignTabs(remaining);
    if (selectedRef.current === id) { setSelected(remaining.at(-1)?.id ?? tabsRef.current.at(-1)?.id ?? commandLineTabsRef.current.at(-1)?.id ?? null); setMetrics(null); }
  }
  function requestClose(id: string) {
    if (commandLineTabsRef.current.some((item) => item.id === id)) {
      const remaining = commandLineTabsRef.current.filter((item) => item.id !== id);
      commandLineTabsRef.current = remaining; setCommandLineTabs(remaining);
      if (selectedRef.current === id) { setSelected(remaining.at(-1)?.id ?? tabsRef.current.at(-1)?.id ?? designTabsRef.current.at(-1)?.id ?? null); setMetrics(null); }
      return;
    }
    if (designTabsRef.current.some((item) => item.id === id)) {
      const state = designStates.current.get(id);
      if (state?.busy) { toast.warning("表设计操作正在进行，请等待完成后再关闭。"); return; }
      if (state?.dirty) setConfirmation({ title: "关闭表设计", description: "此表设计有未保存的修改，关闭后将丢弃这些修改。", label: "放弃修改", destructive: true, action: async () => closeDesign(id) });
      else closeDesign(id);
      return;
    }
    const state = client.getQueryData<DatabaseTransactionStatus>(statusKey(id));
    if (drafts.current.isDirty(id) || state?.state === "active" || results.current.entries.get(id)?.busy) {
      setConfirmation({ title: "关闭查询会话", description: "将放弃此 Tab 未保存的编辑，停止执行并关闭连接。未提交的事务数据将随连接结束回滚。已经提交的操作、DDL 和非事务表写入无法撤销。", label: "关闭并回滚", destructive: true, action: () => close(id) });
    } else void close(id);
  }
  async function close(id: string) {
    const handle = handles.current.get(id);
    try {
      if (handle) {
        handle.cancelRequested = true; handle.stopping = true; repaint();
        try { await closeQueryHandle(handle, releaseSession); }
        catch (error) { if (databaseErrorCode(error) !== "database.cancel_unconfirmed") throw error; toast.warning(databaseError(error)); }
      }
      handle?.finish(); drafts.current.clear(id); handles.current.delete(id); results.current.remove(id); client.removeQueries({queryKey: statusKey(id)});
      const remaining = tabsRef.current.filter((value) => value.id !== id); commitTabs(remaining);
      if (selectedRef.current === id) { setSelected(remaining.at(-1)?.id ?? designTabsRef.current.at(-1)?.id ?? commandLineTabsRef.current.at(-1)?.id ?? null); setMetrics(null); }
      repaint();
    } catch (error) { toast.error(databaseError(error)); }
    finally { if (handle && handles.current.get(id) === handle) { handle.stopping = false; handle.cancelRequested = false; repaint(); } }
  }
  useEffect(() => {
    const item = tabsRef.current.find((value) => value.id === selected);
    if (active && item?.table && !results.current.entries.has(item.id)) void run(item.id, undefined, false, undefined, { type: "browse" });
  }, [selected, active]);
  function refreshTable(id: string, offset?: number, pageSize?: number) {
    const refresh = async () => {
      drafts.current.clear(id);
      if (offset !== undefined || pageSize !== undefined) patchTab(id, { ...(offset === undefined ? {} : { offset }), ...(pageSize === undefined ? {} : { pageSize }) });
      await run(id, undefined, false, undefined, { type: "browse" });
    };
    if (drafts.current.isDirty(id)) setConfirmation({ title: "放弃未保存修改", description: "刷新或翻页将丢弃此表的未保存修改。结果未确认时，请先核对服务器数据。", label: "放弃并刷新", destructive: true, action: refresh });
    else void refresh();
  }
  function saveTable(id: string) {
    const item = tabsRef.current.find((value) => value.id === id);
    setConfirmation({ title: "确认保存表数据", description: `${connections.find((value) => value.id === item?.connectionId)?.config.name ?? ""} · ${item?.database}.${item?.table}：提交 ${drafts.current.count(id)} 行变更。自动提交立即保存；手动事务仍需提交。`, label: "保存", action: async () => {
      await run(id, undefined, false, undefined, { type: "save" });
      const summary = results.current.entries.get(id)?.summary;
      if (summary?.tableSave && !summary.sessionClosed) await run(id, undefined, false, undefined, { type: "browse" });
    } });
  }
  const allTabs = [...tabs, ...designTabs, ...commandLineTabs];
  const fit = Math.max(1, Math.floor((tabGeometry.width + 1) / (tabGeometry.minWidth + 1)));
  const capacity = allTabs.length <= fit ? fit : Math.max(1, Math.floor((tabGeometry.width - tabGeometry.moreWidth - tabGeometry.gap + 1) / (tabGeometry.minWidth + 1)));
  const visibleTabs = allTabs.slice(0, capacity);
  const selectedItem = allTabs.find((item) => item.id === selected);
  if (selectedItem && !visibleTabs.some((item) => item.id === selectedItem.id)) visibleTabs[visibleTabs.length - 1] = selectedItem;
  const visibleIds = new Set(visibleTabs.map((item) => item.id));
  const hiddenTabs = allTabs.filter((item) => !visibleIds.has(item.id));
  const tabIcon = (item: typeof allTabs[number]) => results.current.entries.get(item.id)?.busy || designStates.current.get(item.id)?.busy ? <LoaderCircle className="is-spinning" size={15} aria-label="正在加载" /> : "commandLine" in item ? <TerminalSquare size={15} /> : "category" in item || item.table ? <Table2 size={15} /> : <FileCode2 size={15} />;
  const tabLabel = (item: typeof allTabs[number]) => `${item.title}${drafts.current.isDirty(item.id) || designStates.current.get(item.id)?.dirty ? " *" : ""}${results.current.entries.get(item.id)?.busy || designStates.current.get(item.id)?.busy ? " · 执行中" : ""}`;
  return <div className="database-query-workspace">
    <Tabs.Root value={selected ?? ""} onValueChange={(id) => { setSelected(id); setMetrics(null); }} className="database-query-tabs">
      <div ref={tabsHeader} className="database-query-tabs__header terminal-tabs" hidden={!allTabs.length}>
        <Tabs.List aria-label="数据库标签" className="database-query-tabs__list terminal-tabs__list">{visibleTabs.map((item) => <div className={`database-query-tabs__item terminal-tab${selected === item.id ? " is-active" : ""}`} key={item.id}>
          <Tabs.Trigger value={item.id} className="terminal-tab__select" title={item.title}>{tabIcon(item)}<span>{tabLabel(item)}</span></Tabs.Trigger>
          <button type="button" className="terminal-tab__close" aria-label={`关闭 ${item.title}`} onClick={() => requestClose(item.id)}><X size={13} /></button>
        </div>)}</Tabs.List>
        {!!hiddenTabs.length && <DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="icon-button database-query-tabs__more" aria-label="更多数据库标签" title="更多标签">更多<ChevronDown size={14} /></button></DropdownMenuTrigger><DropdownMenuContent className="database-object-menu database-query-tabs__overflow-menu" align="end" aria-label="更多数据库标签">{hiddenTabs.map((item) => <DropdownMenuItem key={item.id} onSelect={() => { setSelected(item.id); setMetrics(null); }}>{tabIcon(item)}<span title={item.title}>{tabLabel(item)}</span></DropdownMenuItem>)}</DropdownMenuContent></DropdownMenu>}
      </div>
      {selected === null && emptyContent}
      {tab && <Tabs.Content value={tab.id} className={`database-query-tabs__panel${tab.table ? " database-query-tabs__data-panel" : ""}`}>
        {!tab.table && <div className="database-page__toolbar database-query-toolbar">
          <div className="database-query-toolbar__actions">
          <Select value={tab.connectionId} disabled={pending || transactionActive || !!tab.table} onValueChange={(connectionId) => { void changeTarget({ connectionId, database: null, schema: null }).catch((error: unknown) => toast.error(databaseError(error))); }}><SelectTrigger aria-label="查询连接"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu">{connections.map((value) => <SelectItem key={value.id} value={value.id}>{value.config.name}{value.state === "connected" ? "" : " · 未连接"}</SelectItem>)}</SelectContent></Select>
          <Select value={tab.database === null ? "none" : `db:${tab.database}`} disabled={pending || transactionActive || !!tab.table || connection?.state !== "connected"} onValueChange={(value) => { void changeTarget({ database: value === "none" ? null : value.slice(3), schema: null }).catch((error: unknown) => toast.error(databaseError(error))); }}><SelectTrigger aria-label="查询数据库"><SelectValue /></SelectTrigger><SelectContent className="database-select-menu"><SelectItem value="none">不选择数据库</SelectItem>{[...new Set([...(databases.data ?? []), ...(tab.database ? [tab.database] : [])])].map((value) => <SelectItem key={value} value={`db:${value}`}>{value}</SelectItem>)}</SelectContent></Select>
          {!tab.table && <button className="button button--primary" disabled={pending || connection?.state !== "connected"} onClick={() => { void run(tab.id); }}><Play size={14} />运行</button>}<button className="button button--secondary" disabled={!pending || currentHandle?.stopping} onClick={() => { void stop(tab.id); }}><Square size={14} />{currentHandle?.stopping ? "释放中…" : "停止"}</button>

          {transactionActive && <><button className="button button--primary" disabled={pending} onClick={() => { void controlTransaction(tab.id, "commit"); }}>提交</button><button className="button button--secondary" disabled={pending} onClick={() => { void controlTransaction(tab.id, "rollback"); }}>回滚</button></>}
          <button type="button" className="button button--primary" aria-label="新建查询" onClick={() => open()}>新建查询</button>
          </div>
          <div className="database-query-toolbar__editor" role="group" aria-label="SQL 编辑器操作">
            {sqlPanes.actions}
            <button type="button" className="icon-button" title="撤销" aria-label="撤销 SQL 编辑" disabled={!editorHistory.undo} onClick={() => editor.current?.undo()}><Undo2 size={16} /></button>
            <button type="button" className="icon-button" title="重做" aria-label="重做 SQL 编辑" disabled={!editorHistory.redo} onClick={() => editor.current?.redo()}><Redo2 size={16} /></button>
            <button type="button" className="icon-button" title="SQL 美化" aria-label="SQL 美化" aria-busy={formatting} disabled={formatting || !tab.sql.trim()} onClick={() => { void beautifySql(); }}>{formatting ? <LoaderCircle className="is-spinning" size={16} /> : <WandSparkles size={16} />}</button>
            <button type="button" className="icon-button" title={searchOpen ? "关闭搜索" : "搜索 SQL"} aria-label={searchOpen ? "关闭搜索" : "搜索 SQL"} aria-expanded={searchOpen} onClick={() => editor.current?.openSearch()}>{searchOpen ? <X size={16} /> : <Search size={16} />}</button>
            <CopyButton text={tab.sql} className="icon-button database-query-editor__copy" aria-label="复制 SQL" title="复制 SQL" idleLabel="复制 SQL" doneLabel="SQL 已复制" onCopyError={() => toast.error("无法复制 SQL")} />
          </div>

        </div>}
        {tab.table ? <TableDataView key={tab.id} id={tab.id} result={data} drafts={drafts.current} offset={tab.offset} pageSize={tab.pageSize ?? 200} canNewQuery={true} onNewQuery={() => open(tab.database ?? undefined, undefined, tab.schema ?? undefined, tab.connectionId)} active={active} onAutoRefresh={async () => { const status = client.getQueryData<DatabaseTransactionStatus>(statusKey(tab.id)); if (status?.state === "active" || status?.mode === "manual") return true; if (!cellEditing.current && !drafts.current.isDirty(tab.id) && !results.current.entries.get(tab.id)?.busy && !handles.current.get(tab.id)?.stopping) await run(tab.id, undefined, false, undefined, { type: "browse" }); return results.current.entries.get(tab.id)?.summary?.outcome === "completed"; }} onCommit={transactionActive ? () => { void controlTransaction(tab.id, "commit"); } : undefined} onRollback={transactionActive ? () => { void controlTransaction(tab.id, "rollback"); } : undefined} disabled={!!pending || connection?.state !== "connected" || !protection.closeReady} onChange={repaint} onRefresh={(offset, pageSize) => refreshTable(tab.id, offset, pageSize)} onSave={() => saveTable(tab.id)} onCancel={() => setConfirmation({ title: "放弃未保存修改", description: "放弃当前表的全部未保存修改？已写入事务的变更仍需通过事务回滚撤销。", label: "放弃修改", destructive: true, action: async () => { drafts.current.clear(tab.id); repaint(); } })} onEditing={(editing) => { cellEditing.current = editing; }} onPreview={async (identity, column) => {
          await run(tab.id, undefined, false, undefined, { type: "preview", identity, column });
          return results.current.entries.get(tab.id)?.preview ?? null;
        }} onClearPreview={() => { results.current.clearPreview(tab.id); }} /> : <ResizablePanelGroup orientation="vertical"><ResizablePanel className="database-query-pane" style={{ overflow: "hidden" }} defaultSize="50%" minSize="100px">{sqlPanes.render(id => {
            const query = tabs.find(item => item.id === id);
            if (!query) return null;
            const focused = id === tab.id;
            return <Suspense fallback={<span className="database-loading-overlay" role="status" aria-label="正在加载 SQL 编辑器"><LoaderCircle className="is-spinning" size={18} /></span>}>
              <SqlEditor ref={focused ? editor : null} key={id} ariaLabel="SQL 编辑器" fileName="query.sql" initialValue={query.sql}
                onSearchOpenChange={searchOpen => patchTab(id, { searchOpen })} appearance="document" showHistoryInMenu={false}
                onHistoryChange={(undo, redo) => patchTab(id, { history: { undo, redo } })}
                maxLength={1024 * 1024} historyDepth={8} onLimitExceeded={() => toast.warning("内容过长，请缩小 SQL。")}
                onChange={sql => patchTab(id, { sql })} onSave={() => undefined} onExecute={() => { void run(id); }}
                onExecuteSelection={sql => { void run(id, undefined, false, undefined, undefined, sql); }}
                onMetricsChange={metrics => { if (focused) setMetrics(metrics); }} />
            </Suspense>;
          })}</ResizablePanel><ResizableHandle /><ResizablePanel className="database-query-pane" style={{ overflow: "hidden" }} defaultSize="50%" minSize="100px"><QueryResultsView key={`${tab.id}:${data?.generation ?? 0}`} result={data} /></ResizablePanel></ResizablePanelGroup>}
      </Tabs.Content>}
      {commandLineTabs.map((item) => {
        const target = connections.find((value) => value.id === item.connectionId);
        return <Tabs.Content key={item.id} value={item.id} forceMount hidden={selected !== item.id} className="database-query-tabs__panel database-query-tabs__terminal-panel">{target ? <DatabaseCommandLine connection={target} database={item.database} active={active && selected === item.id} /> : <p className="database-muted">连接已移除，请关闭此标签。</p>}</Tabs.Content>;
      })}
      {designTabs.map((item) => <Tabs.Content key={item.id} value={item.id} forceMount hidden={selected !== item.id} className="database-query-tabs__panel database-query-tabs__design-panel">
        <TableDesignDialog presentation="tab" connectionId={item.connectionId} engine={item.engine} database={item.database} schema={item.schema} action="design" table={item.table} category={item.category}
          onCategoryChange={(category) => { const next = designTabsRef.current.map((tab) => tab.id === item.id ? { ...tab, category } : tab); designTabsRef.current = next; setDesignTabs(next); }}
          onStateChange={(state) => { designStates.current.set(item.id, state); repaint(); }}
          onClose={() => requestClose(item.id)} onComplete={() => onTableChanged(item.connectionId)} />
      </Tabs.Content>)}
    </Tabs.Root>
    <ConfirmDialog open={confirmation !== null} title={confirmation?.title ?? "确认操作"} description={confirmation?.description ?? ""} confirmLabel={confirmation?.label ?? "确认"} confirmVariant={confirmation?.destructive ? "destructive" : "primary"} pending={confirming} onOpenChange={(open) => { if (!open) setConfirmation(null); }} onConfirm={async () => { if (!confirmation || confirming) return; setConfirming(true); try { await confirmation.action(); setConfirmation(null); } finally { setConfirming(false); } }} />
  </div>;
});
