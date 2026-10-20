import { forwardRef, lazy, Suspense, useEffect, useImperativeHandle, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { Tabs } from "radix-ui";
import { Play, Plus, Square, X } from "lucide-react";
import { toast } from "sonner";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup, ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import type { TextEditorMetrics } from "../../components/editors/TextCodeEditor";
import { commands, type DatabaseConnectionView, type DatabaseQueryFrame, type DatabaseSessionView, type DatabaseTransactionStatus, type DatabaseTransactionAction } from "../../lib/ipc/bindings";
import { databaseData, databaseError, databaseErrorCode } from "./api";
import { QueryResults } from "./query-results";
import { QueryResultsView } from "./QueryResultsView";

const SqlEditor = lazy(() => import("../../components/editors/TextCodeEditor").then((module) => ({ default: module.TextCodeEditor })));
type Tab = { id: string; title: string; connectionId: string; database: string | null; sql: string };
type Handle = { sessionId: string | null; taskId: string | null; generation: number; stopping: boolean; cancelRequested: boolean; opened: Promise<DatabaseSessionView> | null; submitted: Promise<string> | null; streamRejected: boolean };
export type QueryWorkspaceHandle = { open: (database?: string, table?: string) => void };
type Props = { connections: DatabaseConnectionView[]; selectedConnectionId: string | null; active: boolean; onStatus: (left: string, right: string) => void };

function releaseSession(id: string) {
  return databaseData(commands.closeDatabaseSession(id));
}

export const QueryWorkspace = forwardRef<QueryWorkspaceHandle, Props>(function QueryWorkspace({ connections, selectedConnectionId, active, onStatus }, ref) {
  const client = useQueryClient();
  const statusKey = (id: string) => ["database-session-status", id] as const;
  const [confirmation, setConfirmation] = useState<{ title: string; description: string; label: string; destructive?: boolean; action: () => Promise<void> } | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const tabsRef = useRef(tabs); tabsRef.current = tabs;
  const [selected, setSelected] = useState<string | null>(null);
  const selectedRef = useRef(selected); selectedRef.current = selected;
  const [version, setVersion] = useState(0);
  const [metrics, setMetrics] = useState<TextEditorMetrics | null>(null);
  const results = useRef(new QueryResults());
  const handles = useRef(new Map<string, Handle>());
  const lifecycle = useRef(0);
  const mounted = useRef(false);
  const nextTitle = useRef(1);
  const tab = tabs.find((value) => value.id === selected) ?? null;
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
      throw error;
    }
  }, enabled: active && !!currentHandle?.sessionId && connection?.state === "connected", refetchInterval: active && !!currentHandle?.sessionId ? 2000 : false, retry: false, gcTime: Infinity });
  const transaction = transactionQuery.data;
  const transactionActive = transaction?.state === "active" && connection?.state === "connected";
  const transactionLabel = connection?.state !== "connected" && transaction?.state === "active" ? "连接不可用 · 事务已失效或状态未知" : transactionQuery.error ? "会话已失效，请重新运行" : transaction ? `${transaction.mode === "manual" ? "手动事务" : "自动提交"} · ${{connecting:"连接中",idle:"无活动事务",active:"事务进行中",closed:"会话已关闭",unknown:"服务器状态未知"}[transaction.state]}` : "自动提交 · 未建立会话";
  const pending = currentHandle !== undefined && (data?.busy === true || currentHandle.stopping);
  const databases = useQuery({ queryKey: ["connection-databases", tab?.connectionId], queryFn: () => databaseData(commands.listConnectionDatabases(tab?.connectionId ?? "")), enabled: active && connection?.state === "connected", staleTime: 60_000, gcTime: 60_000, retry: false });

  const repaint = () => { if (mounted.current) setVersion((value) => value + 1); };
  function commitTabs(next: Tab[]) { tabsRef.current = next; setTabs(next); }
  function open(database?: string, table?: string) {
    if (tabsRef.current.length >= 8) { toast.warning("最多打开 8 个查询 Tab。"); return; }
    const connectionId = selectedConnectionId ?? connections[0]?.id;
    if (!connectionId) { toast.warning("请先新建连接。"); return; }
    const quote = (value: string) => `\`${value.replaceAll("`", "``")}\``;
    const item: Tab = { id: crypto.randomUUID(), title: table ?? `查询 ${nextTitle.current++}`, connectionId, database: database ?? null, sql: table && database ? `SELECT * FROM ${quote(database)}.${quote(table)} LIMIT 200;` : "SELECT 1;" };
    commitTabs([...tabsRef.current, item]); setSelected(item.id); setMetrics(null);
  }
  useImperativeHandle(ref, () => ({ open }));
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false; lifecycle.current += 1;
      for (const handle of handles.current.values()) if (handle.sessionId) void releaseSession(handle.sessionId).catch((error: unknown) => toast.error(databaseError(error)));
      for (const item of tabsRef.current) client.removeQueries({ queryKey: statusKey(item.id) });
      handles.current.clear(); results.current.clear();
    };
  }, []);
  useEffect(() => {
    if (active) return;
    lifecycle.current += 1;
    for (const [id, handle] of handles.current) {
      const state = client.getQueryData<DatabaseTransactionStatus>(statusKey(id));
      client.setQueryData(statusKey(id), { mode: state?.mode ?? "autoCommit", state: "unknown" } satisfies DatabaseTransactionStatus);
      if (handle.sessionId) void releaseSession(handle.sessionId).then(() => {
        if (mounted.current && !handles.current.has(id) && tabsRef.current.some((item) => item.id === id)) client.setQueryData(statusKey(id), { mode: state?.mode ?? "autoCommit", state: "closed" } satisfies DatabaseTransactionStatus);
        if (state?.state === "active") toast.warning("隐藏页面已关闭未提交会话；已提交、DDL 与非事务表操作不能撤销。");
      }).catch((error: unknown) => toast.error(databaseError(error)));
    }
    handles.current.clear(); results.current.clear(); setMetrics(null); setVersion((value) => value + 1);
  }, [active]);
  useEffect(() => {
    const state = connection?.state === "connected" ? "已连接" : connection?.state === "connecting" ? "连接中" : "未连接";
    onStatus(tab ? `${connection?.config.name ?? "连接已移除"} · ${state} · ${transactionLabel}${data?.message ? ` · ${data.message}` : ""}` : "", metrics && tab ? `行 ${metrics.row}，列 ${metrics.column} · 选中 ${metrics.selectionLength} · UTF-8` : "");
  }, [version, data?.message, metrics, tab?.id, connection?.config.name, connection?.state, transactionLabel, onStatus]);

  function patchTab(id: string, patch: Partial<Tab>) { commitTabs(tabsRef.current.map((item) => item.id === id ? { ...item, ...patch } : item)); }
  async function changeTarget(patch: Partial<Tab>) {
    if (!tab || pending) return;
    const handle = handles.current.get(tab.id);
    if (handle?.sessionId) await databaseData(commands.closeDatabaseSession(handle.sessionId));
    handles.current.delete(tab.id); results.current.remove(tab.id); client.setQueryData(statusKey(tab.id), {mode:"autoCommit",state:"closed"} satisfies DatabaseTransactionStatus); patchTab(tab.id, patch); repaint();
  }
  async function run(id: string, action?: DatabaseTransactionAction, allowImplicitCommit = false, expectedSql?: string) {
    const item = tabsRef.current.find((value) => value.id === id);
    if (item && expectedSql !== undefined && item.sql !== expectedSql) { toast.warning("SQL 已变化，请重新运行并确认。"); return; }
    if (!item || results.current.entries.get(id)?.busy || handles.current.get(id)?.stopping) return;
    const previousStatus = client.getQueryData<DatabaseTransactionStatus>(statusKey(id));
    if (!action && previousStatus?.mode === "manual" && !handles.current.get(id)?.sessionId) { toast.warning("手动事务会话已结束，请先重建会话；原事务不会恢复。"); return; }
    if (!connections.some((value) => value.id === item.connectionId && value.state === "connected")) { toast.warning("请先连接所选数据库服务器。"); return; }
    if (new TextEncoder().encode(item.sql).length > 1024 * 1024) { toast.warning("SQL 不能超过 1 MiB。"); return; }
    const generation = (handles.current.get(id)?.generation ?? 0) + 1;
    const handle: Handle = { sessionId: handles.current.get(id)?.sessionId ?? null, taskId: null, generation, stopping: false, cancelRequested: false, opened: null, submitted: null, streamRejected: false };
    handles.current.set(id, handle); results.current.begin(id, generation); repaint();
    const phase = lifecycle.current;
    const valid = () => mounted.current && phase === lifecycle.current && handles.current.get(id) === handle;
    try {
      handle.opened = handle.sessionId ? databaseData(commands.getDatabaseSessionStatus(handle.sessionId)).then((status) => { if (valid()) client.setQueryData(statusKey(id), status); return { id: handle.sessionId ?? "", connectionId: item.connectionId, tabId: id, database: item.database }; }) : databaseData(commands.openDatabaseSession({ connectionId: item.connectionId, tabId: id, database: item.database }));
      const wasNew = handle.sessionId === null;
      const session = await handle.opened;
      if (wasNew && valid()) client.setQueryData(statusKey(id), { mode: "autoCommit", state: "connecting" } satisfies DatabaseTransactionStatus);
      handle.sessionId = session.id;
      if (!valid()) { await releaseSession(session.id); return; }
      if (handle.cancelRequested) { await databaseData(commands.closeDatabaseSession(session.id)); handle.stopping = false; handle.sessionId = null; const entry = results.current.entries.get(id); if (entry) { entry.busy = false; entry.message = "查询已停止，会话已释放。"; } if (valid()) client.setQueryData(statusKey(id), {mode: previousStatus?.mode ?? "autoCommit", state: "closed"} satisfies DatabaseTransactionStatus); return; }
      const channel = new Channel<DatabaseQueryFrame>();
      channel.onmessage = (frame) => {
        if (!valid() || handle.streamRejected) return;
        handle.taskId = frame.taskId;
        const accepted = results.current.accept(id, generation, frame, selectedRef.current);
        if (accepted === "limit" || accepted === "sequence") {
          handle.stopping = true; handle.cancelRequested = true; handle.streamRejected = true;
          toast.warning(accepted === "limit" ? "查询结果达到页面 32 MiB 缓存预算，正在停止。" : "查询结果顺序异常，正在关闭会话。");
          void releaseSession(session.id).then(() => { const entry = results.current.entries.get(id); if (entry) { entry.busy = false; entry.message = "结果已停止，请重新运行。"; } handle.stopping = false; handle.sessionId = null; repaint(); }).catch((error: unknown) => { handle.stopping = false; toast.error(databaseError(error)); repaint(); });
          return;
        }
        if (accepted === "stale") return;
        if (frame.payload.type !== "terminal") {
          void databaseData(commands.ackDatabaseQuery(frame.taskId, frame.sequence)).catch((error: unknown) => { if (valid()) { toast.error(databaseError(error)); void releaseSession(session.id).catch((closeError: unknown) => toast.error(databaseError(closeError))); } });
        } else {
          handle.taskId = null; handle.stopping = false;
          client.setQueryData(statusKey(id), frame.payload.transaction);
          if (frame.payload.outcome === "cancelled") { const entry = results.current.entries.get(id); if (entry) entry.message = "查询已停止，会话已释放。"; }
          if (frame.payload.sessionClosed) handle.sessionId = null;
          if (frame.payload.error?.code === "database.implicit_commit_confirmation") setConfirmation({title: "确认执行 DDL", description: `连接 ${connection?.config.name ?? item.connectionId}，数据库 ${item.database ?? "未选择"}。DDL 可能隐式提交当前事务；已提交操作、DDL 和非事务表写入无法回滚。是否执行当前 SQL？`, label: "确认执行", action: () => run(id, undefined, true, item.sql)});
          else if (frame.payload.error && frame.payload.outcome !== "cancelled") toast.warning(databaseError(frame.payload.error));
          if (action && frame.payload.outcome === "completed") toast.success(action === "commit" ? "事务已提交" : action === "rollback" ? "事务已回滚（仅限可回滚事务）" : "事务状态已更新");
        }
        repaint();
      };
      handle.submitted = action ? databaseData(commands.controlDatabaseTransaction({sessionId: session.id, operationId: crypto.randomUUID(), action}, channel)) : databaseData(commands.startDatabaseQuery({ sessionId: session.id, operationId: crypto.randomUUID(), sql: item.sql, timeoutSeconds: 30, allowImplicitCommit }, channel));
      const task = await handle.submitted;
      if (!valid()) { await releaseSession(session.id); return; }
      // Terminal may arrive before the command response. Never revive its task.
      if (results.current.entries.get(id)?.busy) handle.taskId = task;
      if (handle.stopping && handle.sessionId) await databaseData(commands.closeDatabaseSession(handle.sessionId));
    } catch (error) {
      if (valid() && !handle.cancelRequested) {
        const entry = results.current.entries.get(id); if (entry) { entry.busy = false; entry.message = databaseError(error); }
        toast.error(databaseError(error));
      }
      // A command rejected before enqueue did not touch the transaction.
      // Keeping its owned session prevents a busy global slot from rolling back user changes.
      if (valid() && !handle.cancelRequested && handle.sessionId && ["database.busy", "database.invalid_input", "database.limit_exceeded"].includes(databaseErrorCode(error) ?? "")) {
        handle.taskId = null; handle.stopping = false;
        return;
      }
      let closeConfirmed = true;
      if (handle.sessionId) { try { await releaseSession(handle.sessionId); } catch (closeError) { closeConfirmed = false; toast.error(databaseError(closeError)); } }
      handle.sessionId = null; handle.taskId = null; handle.stopping = false;
      if (valid()) client.setQueryData(statusKey(id), {mode: previousStatus?.mode ?? "autoCommit", state: closeConfirmed ? "closed" : "unknown"} satisfies DatabaseTransactionStatus);
    } finally { if (valid()) repaint(); }
  }
  async function stop(id: string) {
    const handle = handles.current.get(id); if (!handle || handle.stopping) return;
    handle.stopping = true; handle.cancelRequested = true; repaint();
    try {
      const sessionId = handle.sessionId ?? (await handle.opened)?.id;
      let task = handle.taskId;
      if (!task && handle.submitted) { try { task = await handle.submitted; } catch { /* run() owns the startup failure and closes its session. */ } }
      if (task) await databaseData(commands.cancelDatabaseQuery(task));
      if (sessionId) await databaseData(commands.closeDatabaseSession(sessionId));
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
  function requestClose(id: string) {
    const state = client.getQueryData<DatabaseTransactionStatus>(statusKey(id));
    if (state?.state === "active" || results.current.entries.get(id)?.busy) {
      setConfirmation({ title: "关闭查询会话", description: "将停止执行并关闭此 Tab 的连接，未提交的事务数据将随连接结束回滚。已经提交的操作、DDL 和非事务表写入无法撤销。", label: "关闭并回滚", destructive: true, action: () => close(id) });
    } else void close(id);
  }
  async function close(id: string) {
    const handle = handles.current.get(id);
    try {
      if (handle) {
        handle.cancelRequested = true; handle.stopping = true; repaint();
        const sessionId = handle.sessionId ?? (await handle.opened)?.id;
        if (sessionId) {
          try { await databaseData(commands.closeDatabaseSession(sessionId)); }
          catch (error) { if (databaseErrorCode(error) !== "database.cancel_unconfirmed") throw error; toast.warning(databaseError(error)); }
        }
      }
      handles.current.delete(id); results.current.remove(id); client.removeQueries({queryKey: statusKey(id)});
      const remaining = tabsRef.current.filter((value) => value.id !== id); commitTabs(remaining);
      if (selectedRef.current === id) { setSelected(remaining.at(-1)?.id ?? null); setMetrics(null); }
      repaint();
    } catch (error) { toast.error(databaseError(error)); }
  }
  return <div className="database-query-workspace">
    <Tabs.Root value={selected ?? ""} onValueChange={(id) => { setSelected(id); setMetrics(null); }} className="database-query-tabs">
      <div className="database-query-tabs__header"><Tabs.List aria-label="查询标签" className="database-query-tabs__list">{tabs.map((item) => <div className="database-query-tabs__item" key={item.id}><Tabs.Trigger value={item.id}>{item.title}{results.current.entries.get(item.id)?.busy ? " · 执行中" : ""}</Tabs.Trigger><button className="icon-button" aria-label={`关闭 ${item.title}`} onClick={() => { requestClose(item.id); }}><X size={13} /></button></div>)}</Tabs.List><button className="button button--primary" disabled={tabs.length >= 8} onClick={() => open()}><Plus size={14} />新建查询</button></div>
      {!tab && <p className="database-muted">新建查询，或从对象树打开表。每次最多 16 个结果集、10000 行。自动提交会立即保存写入；手动事务需提交或回滚。</p>}
      {active && tab && <Tabs.Content value={tab.id} className="database-query-tabs__panel">
        <div className="database-page__toolbar database-query-toolbar">
          <Select value={tab.connectionId} disabled={pending || transactionActive} onValueChange={(connectionId) => { void changeTarget({ connectionId, database: null }).catch((error: unknown) => toast.error(databaseError(error))); }}><SelectTrigger aria-label="查询连接"><SelectValue /></SelectTrigger><SelectContent>{connections.map((value) => <SelectItem key={value.id} value={value.id}>{value.config.name} · {value.state === "connected" ? "已连接" : "未连接"}</SelectItem>)}</SelectContent></Select>
          <Select value={tab.database === null ? "none" : `db:${tab.database}`} disabled={pending || transactionActive || connection?.state !== "connected"} onValueChange={(value) => { void changeTarget({ database: value === "none" ? null : value.slice(3) }).catch((error: unknown) => toast.error(databaseError(error))); }}><SelectTrigger aria-label="查询数据库"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="none">不选择数据库</SelectItem>{[...new Set([...(databases.data ?? []), ...(tab.database ? [tab.database] : [])])].map((value) => <SelectItem key={value} value={`db:${value}`}>{value}</SelectItem>)}</SelectContent></Select>
          <button className="button button--primary" disabled={pending || connection?.state !== "connected"} onClick={() => { void run(tab.id); }}><Play size={14} />运行</button><button className="button button--secondary" disabled={!pending || currentHandle?.stopping} onClick={() => { void stop(tab.id); }}><Square size={14} />{currentHandle?.stopping ? "释放中…" : "停止"}</button><small className="database-muted">Ctrl+Enter · 超时 30 秒</small>
        </div>
        <div className="database-page__toolbar database-transaction-toolbar">
          <Select value={transaction?.mode ?? "autoCommit"} disabled={pending || transactionActive || connection?.state !== "connected"} onValueChange={(value) => { void run(tab.id, value === "manual" ? "setManual" : "setAutoCommit"); }}><SelectTrigger aria-label="事务模式"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="autoCommit">自动提交</SelectItem><SelectItem value="manual">手动事务</SelectItem></SelectContent></Select>
          <button className="button button--primary" disabled={pending || transactionActive || connection?.state !== "connected"} onClick={() => { void run(tab.id, "begin"); }}>开始事务</button>
          <button className="button button--primary" disabled={pending || !transactionActive} onClick={() => { void run(tab.id, "commit"); }}>提交</button>
          <button className="button button--secondary" disabled={pending || !transactionActive} onClick={() => { void run(tab.id, "rollback"); }}>回滚</button>
          {(!currentHandle?.sessionId || transactionQuery.error) && <button className="button button--secondary" disabled={pending || connection?.state !== "connected"} onClick={() => { void (async () => { if (currentHandle?.sessionId) { await releaseSession(currentHandle.sessionId); currentHandle.sessionId = null; } await run(tab.id, transaction?.mode === "manual" ? "setManual" : "setAutoCommit"); })().catch((error: unknown) => toast.error(databaseError(error))); }}>重建会话</button>}
          <span role="status" className="database-muted">{transactionLabel}</span>
        </div>
        <p className="database-transaction-note database-muted" title="关闭、隐藏、断线、退出或空闲 5 分钟会结束会话；仅未提交的事务数据可回滚。已提交操作、DDL 和非事务表操作不能回滚。">关闭、隐藏、断线、退出或空闲 5 分钟会结束会话；已提交、DDL 和非事务表操作不能回滚。</p>
        <ResizablePanelGroup orientation="vertical"><ResizablePanel className="database-query-pane" style={{ overflow: "hidden" }} defaultSize="40%" minSize="100px"><Suspense fallback={<p role="status">正在加载 SQL 编辑器…</p>}><SqlEditor maxLength={1024 * 1024} historyDepth={8} onLimitExceeded={() => toast.warning("内容过长，请缩小 SQL。")} key={tab.id} ariaLabel="SQL 编辑器" fileName="query.sql" initialValue={tab.sql} onChange={(sql) => patchTab(tab.id, { sql })} onSave={() => undefined} onExecute={() => { void run(tab.id); }} onMetricsChange={setMetrics} /></Suspense></ResizablePanel><ResizableHandle /><ResizablePanel className="database-query-pane" style={{ overflow: "hidden" }} defaultSize="60%" minSize="125px"><QueryResultsView key={`${tab.id}:${data?.generation ?? 0}`} result={data} /></ResizablePanel></ResizablePanelGroup>
      </Tabs.Content>}
    </Tabs.Root>
    <ConfirmDialog open={confirmation !== null} title={confirmation?.title ?? "确认操作"} description={confirmation?.description ?? ""} confirmLabel={confirmation?.label ?? "确认"} confirmVariant={confirmation?.destructive ? "destructive" : "primary"} pending={confirming} onOpenChange={(open) => { if (!open) setConfirmation(null); }} onConfirm={async () => { if (!confirmation || confirming) return; setConfirming(true); try { await confirmation.action(); setConfirmation(null); } finally { setConfirming(false); } }} />
  </div>;
});
