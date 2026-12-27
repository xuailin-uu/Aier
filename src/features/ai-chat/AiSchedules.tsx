import { useChatOwner } from "./chat-view";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { CalendarClock, Ellipsis, ListFilter, LoaderCircle, Pause, Pencil, Play, Plus, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";

import { SearchField } from "../../components/ui/SearchField";
import {
  ConfirmDialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
  showSaveSuccessToast, Switch, Table, TableBody, TableCell, TableHead, TableHeader, TableRow,
} from "../../components/ui";
import { commands, type AiScheduleChange, type AiScheduledTask } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { ScheduleDialog, type ScheduleDefaults } from "./ScheduleDialog";
import { nextLabel, ruleLabel } from "./schedule-rule";
import "./schedules.css";

const key = ["ai", "schedules"] as const;

export function useSchedules(onConversationChange: (id: string) => void, enabled = true) {
  const client = useQueryClient();
  const schedules = useQuery({
    queryKey: key, enabled,
    queryFn: () => commandData(commands.listAiSchedules()),
    retry: false,
  });
  useEffect(() => {
    if (!enabled || !isTauri()) return;
    let disposed = false;
    const listening = listen("ai-schedules-changed", () => {
      if (!disposed) void client.invalidateQueries({ queryKey: key });
    });
    void listening.then(() => {
      if (!disposed) void client.invalidateQueries({ queryKey: key });
    }).catch(() => undefined);
    return () => {
      disposed = true;
      void listening.then(unlisten => unlisten()).catch(() => undefined);
    };
  }, [client, enabled]);
  const [seen] = useState(() => new Map<string, string>());
  useEffect(() => {
    if (!enabled) return;
    const ids = new Set<string>();
    for (const task of schedules.data?.tasks ?? []) {
      if (!task.conversationId) continue;
      ids.add(task.id);
      const status = (task.taskId ?? "") + String(task.running);
      if (seen.get(task.id) !== status && task.taskId && (task.running || seen.has(task.id))) {
        onConversationChange(task.conversationId);
      }
      seen.set(task.id, status);
    }
    for (const id of seen.keys()) if (!ids.has(id)) seen.delete(id);
  }, [schedules.data, seen, onConversationChange, enabled]);
  return schedules;
}

export function AiSchedules({ schedules, onOpen, onClose, ...defaults }: ScheduleDefaults & {
  schedules: ReturnType<typeof useSchedules>;
  onOpen: (id: string) => void;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [query, setQuery] = useState("");
  const [pendingOnly, setPendingOnly] = useState(false);
  const [editing, setEditing] = useState<AiScheduledTask | "new" | null>(null);
  const [deleting, setDeleting] = useState<AiScheduledTask | null>(null);
  const { mutate, isPending } = useMutation({
    mutationFn: (change: AiScheduleChange) => commandData(commands.changeAiSchedule(change)),
    onSuccess: (data, change) => {
      client.setQueryData(key, data);
      if (change.action === "save") {
        setEditing(null);
        setQuery("");
        showSaveSuccessToast(change.id ? "定时任务已保存" : "定时任务已创建");
      }
      if (change.action === "remove") setDeleting(null);
      if (change.action === "background") toast.info(change.enabled
        ? "已开启后台值守，窗口隐藏时仍会执行到期任务"
        : "已关闭后台值守，窗口隐藏期间暂停派发新任务");
    },
    onError: error => toast.error("未能更新定时任务", { description: errorMessage(error) }),
  });
  useChatOwner(!!editing || !!deleting || isPending || !!query || pendingOnly);
  const tasks = (schedules.data?.tasks ?? []).filter(task => {
    if (pendingOnly && !task.running && !task.nextRun) return false;
    const model = defaults.models.find(m => m.id === task.input.modelConfigId);
    return [task.input.prompt, ruleLabel(task.input.rule), model?.displayName, model?.providerName]
      .join(" ").toLowerCase().includes(query.trim().toLowerCase());
  }).sort((a, b) => Number(b.running) - Number(a.running)
    || (a.nextRun ? Date.parse(a.nextRun) : Infinity) - (b.nextRun ? Date.parse(b.nextRun) : Infinity));
  return <section className="ai-schedules" aria-label="定时任务">
    <header>
      <h1>定时任务</h1>
      <label className="ai-schedule-guard" title="开启后，关闭主窗口将保留系统托盘图标。右键托盘图标可彻底退出。">
        <Switch checked={schedules.data?.background ?? false} disabled={!schedules.data || isPending}
          onCheckedChange={enabled => mutate({ action: "background", enabled })} aria-label="后台值守" />
        后台值守
      </label>
      <button type="button" className="icon-button" aria-pressed={pendingOnly} title="只看待办和运行中的任务"
        aria-label="只看待办和运行中的任务" onClick={() => setPendingOnly(!pendingOnly)}><ListFilter size={16} /></button>
      <SearchField
        type="search"
        value={query}
        onValueChange={setQuery}
        aria-label="搜索定时任务"
        placeholder="搜索"
      />
      <button className="button button--primary" type="button" disabled={!schedules.data || isPending} onClick={() => setEditing("new")}><Plus size={16} />添加</button>
      <button type="button" className="icon-button" aria-label="关闭定时任务" title="关闭" onClick={onClose}><X size={16} /></button>
    </header>
    <div className="ai-schedules-list">
      <Table stickyHeader>
        <TableHeader><TableRow>
          <TableHead>任务</TableHead><TableHead>下次运行</TableHead><TableHead>已安排</TableHead><TableHead aria-label="操作" />
        </TableRow></TableHeader>
        <TableBody>{tasks.map(task => <TableRow key={task.id}>
          <TableCell>
            <div className="ai-schedule-name">
              <button title={task.input.prompt} disabled={task.running && !task.conversationId} onClick={() =>
                task.conversationId ? onOpen(task.conversationId) : setEditing(task)}>{task.input.prompt}</button>
            </div>
            {task.lastResult && <small title={task.lastResult}>{task.lastResult}</small>}
          </TableCell>
          <TableCell>{task.running ? "运行中" : task.paused ? "已暂停" : task.nextRun ? nextLabel(task.nextRun) : "已结束"}</TableCell>
          <TableCell>{ruleLabel(task.input.rule)}</TableCell>
          <TableCell>
            <div className="ai-schedule-actions">
              {task.running && <LoaderCircle className="is-spinning" aria-label="正在执行定时任务" size={16} />}
              <DropdownMenu>
                <DropdownMenuTrigger asChild><button type="button" className="icon-button" disabled={isPending} aria-label="任务操作"><Ellipsis size={16} /></button></DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  {task.conversationId && <DropdownMenuItem onSelect={() => task.conversationId && onOpen(task.conversationId)}><CalendarClock size={14} />查看执行会话</DropdownMenuItem>}
                  <DropdownMenuItem disabled={task.running} onSelect={() => setEditing(task)}><Pencil size={14} />编辑</DropdownMenuItem>
                  {(task.nextRun || task.paused) && <DropdownMenuItem onSelect={() => mutate({ action: "pause", id: task.id, paused: !task.paused })}>
                    {task.paused ? <Play size={14} /> : <Pause size={14} />}{task.paused ? "恢复" : "暂停后续执行"}
                  </DropdownMenuItem>}
                  <DropdownMenuItem disabled={task.running} variant="destructive" onSelect={() => setDeleting(task)}><Trash2 size={14} />删除</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </TableCell>
        </TableRow>)}</TableBody>
      </Table>
      {schedules.isError ? <p role="alert">{errorMessage(schedules.error)} <button className="button" onClick={() => void schedules.refetch()}>重试</button></p>
        : !tasks.length && <p>{schedules.isLoading ? "正在读取定时任务…" : query.trim() || pendingOnly ? "没有匹配的任务" : "暂无定时任务。点击「添加」，或在会话中说「每天早上 9 点查询最新 AI 新闻」。"}</p>}
    </div>
    {editing && <ScheduleDialog {...defaults} task={editing === "new" ? undefined : editing} pending={isPending}
      onClose={() => setEditing(null)} onSave={input => mutate({ action: "save", id: editing === "new" ? null : editing.id, input })} />}
    <ConfirmDialog title="删除定时任务" description="删除后将不再执行，已有的会话记录会保留。" open={!!deleting} pending={isPending}
      onOpenChange={open => { if (!open) setDeleting(null); }} onConfirm={async () => { if (deleting) mutate({ action: "remove", id: deleting.id }); }} />
  </section>;
}
