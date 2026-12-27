import { useQuery } from "@tanstack/react-query";

import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem } from "../../components/ui";
import { useDatabaseNotice } from "./use-database-notice";
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { useWorkspaceActivity, useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { observeFileTask } from "./file-progress";
import { Channel } from "@tauri-apps/api/core";
import { Dialog } from "radix-ui";
import { Download, FileUp } from "lucide-react";

import { commands, type DatabaseFilePosition, type DatabaseFileTaskFrame } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";

export type DatabaseFileOperation =
  | { kind: "import"; connectionId: string; database: string | null }
  | { kind: "export"; connectionId: string; database: string; schema: string | null; table: string | null };

type Props = {
  operation: DatabaseFileOperation;
  position: DatabaseFilePosition | null;
  onPosition: (file: DatabaseFilePosition) => void;
  onClose: () => void;
  onFinished: (frame: DatabaseFileTaskFrame) => void;
};

type Phase = "idle" | "starting" | "running" | "cancelling" | "finished" | "disconnected";

function formatBytes(value: number) {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KiB`;
  if (value < 1024 * 1024 * 1024) return `${(value / (1024 * 1024)).toFixed(1)} MiB`;
  return `${(value / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
}

export function DatabaseFileTaskDialog({ operation, position, onPosition, onClose, onFinished }: Props) {
  const visible = useWorkspaceActivity();
  const [database, setDatabase] = useState(operation.database ?? "");
  const availableDatabases = useQuery({ queryKey: ["connection-databases", operation.connectionId], queryFn: () => databaseData(commands.listConnectionDatabases(operation.connectionId)), enabled: visible && !operation.database, staleTime: 60_000, retry: false });
  useDatabaseNotice(availableDatabases.error ? databaseError(availableDatabases.error) : "");
  const [phase, setPhase] = useState<Phase>(position ? "running" : "idle");
  const [frame, setFrame] = useState<DatabaseFileTaskFrame | null>(null);
  const [error, setError] = useState("");
  useDatabaseNotice(error);
  const [includeStructure, setIncludeStructure] = useState(position?.structure ?? true);
  const [includeData, setIncludeData] = useState(position?.data ?? true);
  const phaseRef = useRef(phase);
  const initial = useRef<Channel<DatabaseFileTaskFrame> | null>(null);
  const current = useRef(position);
  const lastSequence = useRef(-1);
  const mounted = useRef(false);
  const [retry, setRetry] = useState(0);
  const id = position?.taskId;
  const observing = visible || phase === "cancelling";
  useWorkspaceTabLease("/database", !id || phase === "disconnected");
  useWorkspaceLease("/database", phase === "starting" || phase === "cancelling", "pending");

  function updatePhase(next: Phase) {
    phaseRef.current = next;
    setPhase(next);
  }

  function receive(next: DatabaseFileTaskFrame) {
    const task = current.current;
    if (!mounted.current || !task || task.taskId !== next.taskId || next.sequence <= lastSequence.current) return;
    lastSequence.current = next.sequence;
    setFrame(next);
    if (next.terminal) {
      updatePhase("finished");
      if (!task.notified) {
        current.current = { ...task, notified: true };
        onPosition(current.current);
        onFinished(next);
      }
    } else if (phaseRef.current !== "cancelling") {
      updatePhase("running");
    }
  }

  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const deliver = useEffectEvent(receive);
  const failed = useEffectEvent((message: string, code: string | null) => {
    if (!mounted.current || phaseRef.current === "finished") return;
    setError(message);
    // An unavailable progress feed is not a terminal receipt. Keep the
    // retry/cancel controls until the host confirms the task no longer exists.
    if (code === "database.not_found") {
      updatePhase("finished");
      if (current.current) {
        current.current = { ...current.current, notified: true };
        onPosition(current.current);
      }
    } else {
      updatePhase("disconnected");
    }
  });
  useEffect(() => {
    if (!id) return;
    const channel = initial.current;
    initial.current = null;
    if (!observing && !channel) return;
    const unsubscribe = observeFileTask(id, channel, deliver, failed);
    if (!observing) unsubscribe();
    else return unsubscribe;
  }, [id, observing, retry]);

  async function start() {
    if (!database || phaseRef.current !== "idle" || (operation.kind === "export" && !includeStructure && !includeData)) return;
    setError("");
    setFrame(null);
    updatePhase("starting");
    const channel = new Channel<DatabaseFileTaskFrame>();
    let early: DatabaseFileTaskFrame | undefined;
    channel.onmessage = next => {
      if (current.current) receive(next);
      else if (!early || early.sequence < next.sequence) early = next;
    };
    try {
      const taskId = operation.kind === "import"
        ? await databaseData(commands.startDatabaseScript({ connectionId: operation.connectionId, database }, channel))
        : await databaseData(commands.startDatabaseExport({ connectionId: operation.connectionId, database, schema: operation.schema, table: operation.table, includeStructure, includeData }, channel));
      if (!mounted.current) {
        if (taskId) await databaseData(commands.cancelDatabaseFileTask(taskId));
        return;
      }
      if (taskId === null) {
        onClose();
        return;
      }
      initial.current = channel;
      current.current = {
        taskId, connectionId: operation.connectionId, database, export: operation.kind === "export",
        schema: operation.kind === "export" ? operation.schema : null,
        table: operation.kind === "export" ? operation.table : null,
        structure: includeStructure, data: includeData, notified: false,
      };
      onPosition(current.current);
      updatePhase("running");
      if (early) receive(early);
    } catch (cause) {
      if (mounted.current) {
        setError(databaseError(cause));
        updatePhase("idle");
      }
    }
  }

  async function cancel() {
    if (!id || !["running", "disconnected"].includes(phaseRef.current)) return;
    setError("");
    const previous = phaseRef.current;
    updatePhase("cancelling");
    try {
      await databaseData(commands.cancelDatabaseFileTask(id));
      if (mounted.current && phaseRef.current === "cancelling") setRetry(value => value + 1);
    } catch (cause) {
      if (mounted.current && phaseRef.current !== "finished") {
        setError(databaseError(cause));
        updatePhase(previous);
      }
    }
  }

  const title = operation.kind === "import"
    ? "运行 SQL 文件"
    : operation.table
      ? `导出数据表 ${operation.table}`
      : `导出数据库 ${database || "尚未选择数据库"}`;
  const isActive = phase !== "idle" && phase !== "finished";
  useDatabaseNotice(frame?.error ? databaseError(frame.error) : "");
  useDatabaseNotice(frame?.partial && frame.terminal ? "之前已完成的语句可能已提交；这些更改无法通过取消撤销。" : "", "warning");
  const progressLabel = frame?.phase === "validating"
    ? "正在预检 SQL 文件"
    : frame?.phase === "executing"
      ? "正在执行 SQL 文件"
      : frame?.phase === "exporting"
        ? "正在导出数据"
        : frame?.phase === "completed"
          ? "已完成"
          : "准备中";
  const fraction = frame?.totalBytes && frame.totalBytes > 0
    ? Math.min(frame.bytesProcessed, frame.totalBytes)
    : undefined;
  const outcomeLabel = frame?.outcome === "completed"
    ? "操作已完成。"
    : frame?.outcome === "cancelled"
      ? "操作已取消。"
      : frame?.outcome === "failed"
        ? "操作失败。"
        : "";

  return <Dialog.Root open={visible} onOpenChange={(open) => { if (!open && !isActive) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content database-scroll-surface database-file-task-dialog" aria-describedby="database-file-task-description">
        <div className="dialog-heading">
          <Dialog.Title>{title}</Dialog.Title>
          <DialogCloseButton aria-label="关闭文件操作窗口" disabled={isActive} />
        </div>
        <Dialog.Description id="database-file-task-description">
          {operation.kind === "import"
            ? `目标数据库：${database || "尚未选择数据库"}。运行前会完整预检语句边界、编码和受支持范围；执行失败时，已提交的语句无法撤销。`
            : `来源：${database || "尚未选择数据库"}${operation.table ? `.${operation.table}` : ""}。数据导出采用 InnoDB 一致性快照；未完成的临时文件不会替换已有目标。`}
        </Dialog.Description>
        {!operation.database && <label className="field-label">数据库<Select value={database} disabled={isActive} onValueChange={setDatabase}><SelectTrigger aria-label="运行 SQL 文件的目标数据库"><SelectValue placeholder="请选择目标数据库" /></SelectTrigger><SelectContent className="database-select-menu">{availableDatabases.data?.map((name) => <SelectItem key={name} value={name}>{name}</SelectItem>)}</SelectContent></Select></label>}
        {operation.kind === "export" && phase === "idle" && <fieldset className="database-file-task-dialog__options">
          <legend>导出内容</legend>
          <label><input type="checkbox" checked={includeStructure} onChange={(event) => setIncludeStructure(event.target.checked)} />表结构</label>
          <label><input type="checkbox" checked={includeData} onChange={(event) => setIncludeData(event.target.checked)} />表数据</label>
        </fieldset>}
        {(isActive || frame) && <section className="database-file-task-dialog__progress" aria-label="文件操作进度">
          <div><strong>{outcomeLabel || progressLabel}</strong>{phase === "cancelling" && <span className="database-muted">正在确认任务已停止…</span>}</div>
          <progress max={frame?.totalBytes ?? undefined} value={fraction} aria-label={progressLabel} />
          <small className="database-muted">
            {frame?.totalBytes !== null && frame?.totalBytes !== undefined
              ? `${formatBytes(frame.bytesProcessed)} / ${formatBytes(frame.totalBytes)}`
              : `${formatBytes(frame?.bytesProcessed ?? 0)} 已写入`}
            {frame?.statementsTotal !== null && frame?.statementsTotal !== undefined && ` · ${frame.statementsCompleted} / ${frame.statementsTotal} 条语句`}
            {frame && frame.rowsExported > 0 && ` · ${frame.rowsExported} 行`}
          </small>
        </section>}





        <div className="dialog-actions">
          {!isActive && <Dialog.Close className="button button--secondary">关闭</Dialog.Close>}
          {phase === "idle" && <button className="button button--primary" disabled={!database || operation.kind === "export" && !includeStructure && !includeData} onClick={() => { void start(); }}>
            {operation.kind === "import" ? <><FileUp size={14} />选择 SQL 文件</> : <><Download size={14} />选择保存位置</>}
          </button>}
          {phase === "starting" && <button className="button button--secondary" disabled>正在打开文件对话框…</button>}
          {phase === "disconnected" && <button className="button button--secondary" onClick={() => {
            setError("");
            setRetry(value => value + 1);
          }}>重新读取进度</button>}
          {(phase === "running" || phase === "disconnected") && <button className="button button--secondary" onClick={() => { void cancel(); }}>取消操作</button>}
          {phase === "cancelling" && <button className="button button--secondary" disabled>正在停止…</button>}
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
