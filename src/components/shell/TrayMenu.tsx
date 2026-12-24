import { useCallback, useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { emitTo } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Bot, CircleHelp, Monitor, PauseCircle, Plus, Power, Settings } from "lucide-react";
import { commands, type TrayChatTask } from "../../lib/ipc/bindings";
import { trayDestination, trayNavigationKey } from "../../lib/tray-navigation";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { useApplyTheme } from "./AppShell";
import "./tray-menu.css";

function taskLabel(task: TrayChatTask) {
  if (task.status === "cancelling") return "正在停止";
  if (task.approval) return "等待批准";
  if (task.waitingForInput) return "等待你回答";
  if (task.status === "paused") return "已暂停";
  if (task.status === "pausing") return "正在暂停";
  if (task.compressing) return "正在压缩上下文";
  if (task.step) return task.step;
  return task.agent ? "智能体执行中" : "正在生成回复";
}

export function TrayMenu() {
  useApplyTheme();
  const [confirm, setConfirm] = useState(false);
  const [failed, setFailed] = useState(false);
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
  const waiting = rows.filter(row => row.waitingForInput).length;
  const summary = tasks.isError ? "任务读取失败" : tasks.isPending ? "正在读取任务"
    : !rows.length ? "后台空闲" : approvals ? rows.length + " 个任务 · " + approvals + " 待批准"
    : waiting ? rows.length + " 个任务 · " + waiting + " 待回答"
    : rows.every(row => row.status === "paused") ? rows.length + " 个任务已暂停" : rows.length + " 个任务进行中";

  const dispatch = useCallback(async (action: string) => {
    if (busy) return;
    setBusy(true);
    try {
      if (trayDestination(action)) localStorage.setItem(trayNavigationKey, action);
      await emitTo("tray-popup", "tray-action", action);
    } catch {
      setFailed(true);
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
        {rows.map(task => {
          const Icon = task.waitingForInput ? CircleHelp : task.status === "paused" ? PauseCircle : Bot;
          return <button key={task.conversationId} disabled={busy} onClick={() => void dispatch("conversation:" + task.conversationId)}>
            <Icon size={16} data-waiting={task.waitingForInput}/>
            <span title={task.title}>{task.title || "未命名会话"}<small title={taskLabel(task)}>{taskLabel(task)}</small></span>
            <aside>
              {task.subagents > 0 && <small>{task.subagents} 子代理</small>}
              <time>{Math.floor(task.elapsedSeconds / 60)}:{String(Math.floor(task.elapsedSeconds % 60)).padStart(2, "0")}</time>
            </aside>
          </button>;
        })}
      </section>
      {failed && <span role="alert">未能执行操作，请重试</span>}
      <footer>
        <button disabled={busy} onClick={() => void dispatch("open")}><Monitor size={15}/>打开页面</button>
        <button disabled={busy} onClick={() => rows.length || !tasks.isSuccess ? setConfirm(true) : void dispatch("exit")}><Power size={15}/>退出</button>
      </footer>
      <ConfirmDialog open={confirm} title="确定退出 Aier？" description="退出会停止正在执行的任务。" confirmLabel="停止并退出"
        onOpenChange={setConfirm} onConfirm={() => dispatch("exit")} />
    </main>
  );
}
