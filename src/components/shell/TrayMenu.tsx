import { useCallback, useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { emitTo } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Bot, Box, MessageCircleQuestion, Monitor, Pause, Play, Plus, Power, Settings, ShieldCheck, Square } from "lucide-react";
import { AiEntityIcon } from "../../features/ai-settings/chat";
import { SubagentAvatar } from "../ai-elements/SubagentAvatar";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { commands, type TrayChatTask } from "../../lib/ipc/bindings";
import { trayDestination, trayNavigationKey } from "../../lib/tray-navigation";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { useApplyTheme } from "./AppShell";
import "./tray-menu.css";

function taskTitle(task: TrayChatTask) {
  return stripUserSkillPrefix(task.title) || "未命名会话";
}

function taskLabel(task: TrayChatTask) {
  if (task.status === "cancelling") return "正在停止";
  if (task.approval) return "需要手动授权";
  if (task.waitingForInput) return "需要人工输入";
  if (task.status === "paused") return "已暂停";
  if (task.status === "pausing") return "正在暂停";
  if (task.compressing) return "正在压缩上下文";
  return task.step && stripUserSkillPrefix(task.step);
}

type TaskAction = "pause" | "resume" | "stop";

export function TrayTaskRow({ task, busy, pending, open, control }: {
  task: TrayChatTask;
  busy: boolean;
  pending: boolean;
  open: () => void;
  control: (action: TaskAction) => void;
}) {
  const title = taskTitle(task);
  const label = taskLabel(task);
  const paused = task.status === "paused";
  const stopping = task.status === "cancelling";
  const waiting = !stopping && task.waitingForInput;
  const running = task.status === "running" && !waiting;
  const Attention = task.approval ? ShieldCheck : MessageCircleQuestion;
  const Toggle = paused ? Play : Pause;
  const toggleTitle = paused ? "继续任务" : "暂停任务";
  const { model, subagentIds } = task;
  const modelName = model?.displayName || model?.modelId || "模型信息不可用";
  return (
    <div className="tray-task" data-attention={waiting ? task.approval ? "approval" : "input" : undefined}>
      <button className="tray-task__open" disabled={busy} onClick={open} title={title}>
        <span className="tray-task__model" data-running={running} title={modelName}
          role="img" aria-label={running ? modelName + "，运行中" : modelName}>
          {model ? <AiEntityIcon kind="model" modelId={model.modelId} icon={model.icon} providerIcon={model.providerIcon} />
            : <Box size={16} aria-hidden />}
        </span>
        <span className="tray-task__body">
          <span className="tray-task__title">{title}</span>
          {(label || subagentIds.length > 0) && (
            <span className="tray-task__detail">
              {label && (
                <small title={label}>
                  {waiting && <Attention size={14} aria-hidden />}
                  <span>{label}</span>
                </small>
              )}
              {subagentIds.length > 0 && (
                <span className="tray-task__agents" aria-label={subagentIds.length + " 个子智能体"} role="img">
                  {subagentIds.map(id => <SubagentAvatar key={id} id={id} size={17} className="tray-task__avatar" />)}
                </span>
              )}
            </span>
          )}
        </span>
        <time>{Math.floor(task.elapsedSeconds / 60)}:{String(Math.floor(task.elapsedSeconds % 60)).padStart(2, "0")}</time>
      </button>
      {task.agent && (
        <button className="icon-button" disabled={busy || pending || (!running && !paused)}
          aria-label={toggleTitle + " " + title} title={toggleTitle} onClick={() => control(paused ? "resume" : "pause")}>
          <Toggle size={15} fill="currentColor" aria-hidden />
        </button>
      )}
      <button className="icon-button tray-task__stop" disabled={busy || pending || stopping}
        aria-label={"结束任务 " + title} title="结束任务" onClick={() => control("stop")}>
        <Square size={13} fill="currentColor" aria-hidden />
      </button>
    </div>
  );
}

export function TrayMenu() {
  useApplyTheme();
  const [confirm, setConfirm] = useState<"exit" | TrayChatTask | null>(null);
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const tasks = useQuery({
    queryKey: ["tray-chat-tasks"],
    refetchInterval: 2000,
    queryFn: async () => {
      const result = await commands.listTrayChatTasks();
      if (result.status === "error") throw result.error;
      return result.data;
    },
  });
  const rows = tasks.data ?? [];
  const approvals = rows.filter(row => row.approval).length;
  const waiting = rows.filter(row => row.waitingForInput && !row.approval).length;
  const attention = [approvals && approvals + " 待授权", waiting && waiting + " 待输入"].filter(Boolean).join(" · ");
  const summary = tasks.isError ? "任务读取失败" : tasks.isPending ? "正在读取任务"
    : !rows.length ? "后台空闲" : attention || (
      rows.every(row => row.status === "paused") ? rows.length + " 个任务已暂停" : rows.length + " 个任务进行中"
    );

  async function controlTask(task: TrayChatTask, action: TaskAction) {
    const { taskId, conversationId } = task;
    if (busy || pending.has(taskId)) return;
    setPending(ids => new Set(ids).add(taskId));
    const reason = action === "stop" ? "未能结束任务" : action === "pause" ? "未能暂停任务" : "未能继续任务";
    setFailure("");
    try {
      const result = action === "stop"
        ? await commands.stopTrayChatTask(taskId)
        : await commands.setTrayChatTaskPaused(conversationId, taskId, action === "pause");
      if (result.status === "error") setFailure(result.error.message || reason);
    } catch {
      setFailure(reason);
    } finally {
      if (action === "stop") setConfirm(null);
      await tasks.refetch();
      setPending(ids => {
        const next = new Set(ids);
        next.delete(taskId);
        return next;
      });
    }
  }

  const dispatch = useCallback(async (action: string) => {
    if (busy) return;
    setBusy(true);
    try {
      if (trayDestination(action)) localStorage.setItem(trayNavigationKey, action);
      await emitTo("tray-popup", "tray-action", action);
    } catch {
      setFailure("未能执行操作，请重试");
      setBusy(false);
      localStorage.removeItem(trayNavigationKey);
    }
  }, [busy]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (confirm || busy) return;
      if (event.key === "Escape") void getCurrentWindow().close();
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        const buttons = [...document.querySelectorAll<HTMLButtonElement>(".tray-menu button:enabled")];
        if (!buttons.length) return;
        event.preventDefault();
        const current = buttons.findIndex(button => button === document.activeElement);
        const next = event.key === "ArrowDown" ? current + 1 : current <= 0 ? buttons.length - 1 : current - 1;
        buttons[next % buttons.length]?.focus();
      }
      if (event.ctrlKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        void dispatch("new");
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, confirm, dispatch]);

  return (
    <main className="tray-menu" aria-label="Aier 托盘菜单">
      <header>
        <Bot size={18}/><strong>Aier</strong><span role="status">{summary}</span>
        <button disabled={busy} aria-label="设置" title="设置" onClick={() => void dispatch("settings")}><Settings size={16}/></button>
      </header>
      <button className="button button--primary" disabled={busy} onClick={() => void dispatch("new")}>
        <Plus size={16}/>新建会话<kbd>Ctrl+N</kbd>
      </button>
      <h2>运行中任务 <span>{tasks.data ? rows.length : "…"}</span></h2>
      <section className="tray-tasks" aria-label="运行中任务">
        {tasks.isError && <button onClick={() => void tasks.refetch()}>重新读取任务</button>}
        {tasks.isSuccess && !rows.length && <p>暂无运行中的任务<br/>点击「新建会话」开始新任务</p>}
        {rows.map(task => (
          <TrayTaskRow key={task.taskId} task={task} busy={busy} pending={pending.has(task.taskId)}
            open={() => void dispatch("conversation:" + task.conversationId)}
            control={action => action === "stop" ? setConfirm(task) : void controlTask(task, action)} />
        ))}
      </section>
      {failure && <span role="alert">{failure}</span>}
      <footer>
        <button disabled={busy} onClick={() => void dispatch("open")}><Monitor size={15}/>打开页面</button>
        <button disabled={busy} onClick={() => rows.length || !tasks.isSuccess ? setConfirm("exit") : void dispatch("exit")}><Power size={15}/>退出</button>
      </footer>
      <ConfirmDialog open={confirm === "exit"} title="确定退出 Aier？" description="退出会停止正在执行的任务。" confirmLabel="停止并退出"
        onOpenChange={() => setConfirm(null)} onConfirm={() => dispatch("exit")} />
      {confirm && confirm !== "exit" && (
        <ConfirmDialog open title="确定结束任务？" description={<>将停止「<bdi className="tray-stop-title">{taskTitle(confirm)}</bdi>」的本轮执行。</>}
          confirmLabel="结束任务" pending={pending.has(confirm.taskId)} pendingLabel="正在结束…"
          onOpenChange={() => setConfirm(null)} onConfirm={() => controlTask(confirm, "stop")} />
      )}
    </main>
  );
}
