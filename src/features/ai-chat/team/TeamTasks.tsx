import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronLeft, ChevronRight, Circle, CircleAlert, CircleCheck, CircleDashed, CirclePause, CircleStop, CircleX, Pause, Play, RotateCcw, SlidersHorizontal, Square } from "lucide-react";
import { Collapsible } from "radix-ui";
import { lazy, Suspense, useMemo, useRef, useState } from "react";

import { DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger } from "../../../components/ui";
import { SearchField } from "../../../components/ui/SearchField";
import * as Tabs from "../../../components/ui/ResponsiveTabs";
import { AgentQuestionPanel } from "../AgentQuestionPanel";
import { memberLabel, Portrait, type TeamControls } from "./TeamDirectory";
import { TeamFileCard } from "./TeamFiles";
import { memberOption } from "./team-mentions";
import { teamFileBelongsTo } from "./team-files";
import { deduplicateRequests, TeamUsage } from "./TeamUsage";
import type { TeamFile, TeamJob, TeamRoom, TeamTurn } from "./team-api";
import { isActive, isExecuting, messageTime, type TeamDraft } from "./team-view";
import "./team-tasks.css";

const TeamExecution = lazy(() => import("./TeamExecution").then(m => ({ default: m.TeamExecution })));
const labels: Record<string, string> = {
  planning: "规划中", queued: "排队中", running: "执行中", inherited: "执行中", waiting: "等待中",
  done: "已完成", failed: "失败", blocked: "受阻", partial: "部分完成", paused: "已暂停", pausing: "暂停中",
  cancelled: "已停止", cancelling: "停止中", interrupted: "已中断", summarizing: "汇总中", superseded: "已修订",
};
const categories = ["执行中", "等待中", "已暂停", "受阻", "部分完成", "失败", "已中断", "已停止", "已完成"];

function category(turn: TeamTurn) {
  if (isExecuting(turn)) return "执行中";
  if (turn.jobs.some(j => j.question)) return "受阻";
  if (turn.status === "paused") return "已暂停";
  return isActive(turn.status) ? "等待中" : labels[turn.status] ?? "受阻";
}

export function taskList(turns: TeamTurn[], query: string, filter: string) {
  const key = query.trim().toLocaleLowerCase();
  return turns.filter(turn => (!filter || category(turn) === filter) &&
    [turn.title, turn.text, ...turn.jobs.map(j => j.goal)].some(text => text.toLocaleLowerCase().includes(key)));
}

function Status({ status }: { status: string }) {
  const Icon = status === "done" ? CircleCheck : status === "paused" || status === "pausing" ? CirclePause :
    status === "cancelled" ? CircleStop : status === "failed" ? CircleX : status === "blocked" || status === "interrupted" || status === "partial" ?
    CircleAlert : status === "queued" ? Circle : CircleDashed;
  return <Icon className="team-state-icon" data-state={status} size={15} aria-label={labels[status] ?? "未完成"} />;
}

type Props = TeamControls & {
  room: TeamRoom;
  draft: TeamDraft;
  turns: TeamTurn[];
  tasks: TeamTurn[];
  turnId: string | null;
  onSelect: (id: string | null) => void;
  onMessage: (id: string) => void;
  onPreview: (file: TeamFile) => void;
  onInsert: (file: TeamFile) => void;
};

function TasksIndex({ tasks, onSelect, draft, room, selected, refresh }: Pick<Props, "tasks" | "onSelect" | "draft" | "room"> & {
  selected?: string | undefined;
  refresh: () => void;
}) {
  const list = useRef<HTMLDivElement>(null);
  const rows = useMemo(() => categories.flatMap(name => {
    const entries = tasks.filter(t => category(t) === name);
    const records: (TeamTurn | { category: string; count: number })[] = entries;
    return entries.length ? [{ category: name, count: entries.length }, ...records] : [];
  }), [tasks]);
  const virtual = useVirtualizer({
    useAnimationFrameWithResizeObserver: true,
    getScrollElement: () => list.current, count: rows.length, overscan: 4,
    estimateSize: i => { const row = rows[i]; return !row || "category" in row ? 42 : row.status === "done" ? 46 : 78; },
    getItemKey: i => { const row = rows[i]!; return "category" in row ? row.category : row.id; },
  });
  return <div className="team-records">
    <div className="team-row team-task-search">
      <SearchField aria-label="搜索任务" placeholder="搜索任务" value={draft.query ?? ""} onValueChange={v => { draft.query = v; refresh(); }} />
      <DropdownMenu>
        <DropdownMenuTrigger className="icon-button" title="筛选任务" aria-label="筛选任务" aria-pressed={!!draft.filter}><SlidersHorizontal size={16} /></DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuRadioGroup value={draft.filter ?? ""} onValueChange={v => { draft.filter = v; refresh(); }}>
            {["", ...categories].map(name => <DropdownMenuRadioItem key={name} value={name}>{name || "全部"}</DropdownMenuRadioItem>)}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
    <div className="team-scroll team-task-index" ref={list}>
      {!rows.length && <p className="team-empty">{draft.query || draft.filter ? "没有匹配任务" : "暂无任务记录"}</p>}
      <div className="team-record-list" style={{ height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map(item => {
          const turn = rows[item.index]!;
          const row = { position: "absolute" as const, transform: "translateY(" + item.start + "px)", width: "100%", top: 0 };
          if ("category" in turn) return <div key={item.key} style={row} ref={virtual.measureElement} data-index={item.index}>
            <div className="team-row team-task-category">{turn.category}<span>{turn.count}</span></div>
          </div>;
          const done = turn.jobs.filter(j => j.status === "done").length;
          const members = turn.roster.filter(m => turn.jobs.some(j => j.memberId === m.id));
          return <div key={item.key} ref={virtual.measureElement} data-index={item.index} style={row}>
            <button className="team-task" type="button" data-active={selected === turn.id} data-done={turn.status === "done"}
              aria-pressed={selected === turn.id} onClick={() => { draft.jobId = null; onSelect(turn.id); }}>
              <span className="team-row"><Status status={turn.status} />
                <b className="team-grow team-ellipsis">{turn.title || turn.text || turn.jobs[0]?.goal}</b>
                <time dateTime={turn.createdAt}>{messageTime(turn.createdAt)}</time><ChevronRight size={14} />
              </span>
              {turn.status !== "done" && <span className="team-row">
                <span className="team-faces">{members.map(m => <Portrait member={m} key={m.id} size={19} showName={room.showNames} />)}</span>
                <progress max={turn.jobs.length} value={done} aria-label="任务进度" /><small>{done}/{turn.jobs.length}</small>
              </span>}
            </button>
          </div>;
        })}
      </div>
    </div>
  </div>;
}

export function jobUsage(turn: TeamTurn, job: TeamJob) {
  const entries = deduplicateRequests(turn.usage.filter(u => job.runIds.includes(u.runId)));
  if (!entries.length || entries.some(u => u.inputTokens == null || u.outputTokens == null)) return null;
  return entries.reduce((sum, u) => sum + (u.inputTokens ?? 0) + (u.outputTokens ?? 0), 0);
}

function Record({ turn, ...props }: Props & { turn: TeamTurn }) {
  const { data, draft, act, pending, onSelect, room, onPreview, onInsert, onMessage, turns } = props;
  const [tab, setTab] = useState("execution");
  const [chosen, setChosen] = useState(draft.jobId);
  const [owner, setOwner] = useState("");
  const done = turn.jobs.filter(j => j.status === "done").length;
  const versions = turns.filter(t => t.roomId === room.id && t.generation === room.generation && t.projectId === room.projectId && t.taskId && t.taskId === turn.taskId);
  const runIds = new Set(turn.jobs.flatMap(j => j.runIds));
  const artifacts = data.files.filter(f => teamFileBelongsTo(room, f) &&
    f.artifact && runIds.has(f.artifact.conversationId));
  const related = data.messages.filter(m => m.roomId === room.id && m.generation === room.generation && turn.taskId && m.taskIds.includes(turn.taskId));
  const members = turn.roster.filter(m => turn.jobs.some(j => j.memberId === m.id));
  const current = chosen ?? turn.jobs.find(j => j.question || ["running", "failed", "paused"].includes(j.status))?.id;
  const busy = isActive(turn.status);
  const suspended = turn.status === "paused" || turn.status === "pausing";
  const pauseText = suspended ? "继续任务" : "暂停任务";
  const title = turn.title || turn.text || turn.jobs[0]?.goal;
  return <section className="team-record" aria-label="执行记录">
    <div className="team-row team-record-head">
      <button className="icon-button team-back" title="返回任务列表" aria-label="返回任务列表" onClick={() => { onSelect(null); draft.jobId = null; }}><ChevronLeft size={17} /></button>
      <strong className="team-grow team-ellipsis" title={title}>{title}</strong>
      <small>{done}/{turn.jobs.length}</small>
      {busy && !turn.legacy && <>
        <button type="button" className="icon-button" title={pauseText} aria-label={pauseText}
          disabled={pending || ["cancelling", "summarizing", "pausing"].includes(turn.status)}
          onClick={() => void act({ kind: "pause", turnId: turn.id, paused: !suspended }).catch(() => {})}>
          {suspended ? <Play size={15} /> : <Pause size={15} />}</button>
        <button type="button" className="icon-button" title="停止任务" aria-label="停止任务" disabled={pending || turn.status === "cancelling"}
          onClick={() => void act({ kind: "cancel", turnId: turn.id }).catch(() => {})}><Square size={15} /></button>
      </>}
    </div>
    <Tabs.Root value={tab} onValueChange={setTab} className="team-scroll team-record-content">
      <div className="team-row team-record-mode">
        <div className="team-grow">
          <Tabs.List aria-label="任务视图">
            <Tabs.Trigger value="execution">执行记录</Tabs.Trigger>
            <Tabs.Trigger value="artifacts">产物</Tabs.Trigger>
            <Tabs.Trigger value="usage">用量</Tabs.Trigger>
          </Tabs.List>
        </div>
        <small>{turn.jobs.some(j => j.question) ? "待确认" : labels[turn.status]}</small>
        {tab === "execution" && members.length > 1 && <DropdownMenu>
          <DropdownMenuTrigger className="icon-button" title="按成员筛选" aria-label="按成员筛选" aria-pressed={!!owner}><SlidersHorizontal size={14} /></DropdownMenuTrigger>
          <DropdownMenuContent align="end"><DropdownMenuRadioGroup value={owner} onValueChange={setOwner}>
            <DropdownMenuRadioItem value="">所有成员</DropdownMenuRadioItem>
            {members.map(m => <DropdownMenuRadioItem key={m.id} value={m.id} aria-label={memberOption(m, members, room.showNames)}>
              <Portrait member={m} size={19} showName={room.showNames} />{memberLabel(m)}{room.showNames && " · " + m.name}
            </DropdownMenuRadioItem>)}
          </DropdownMenuRadioGroup></DropdownMenuContent>
        </DropdownMenu>}
      </div>
      <Tabs.Content value="artifacts">{artifacts.length ? artifacts.map(file => <TeamFileCard key={file.id} room={room} file={file}
        onPreview={() => onPreview(file)} onInsert={() => onInsert(file)} />)
        : <p className="team-empty">暂无产物</p>}</Tabs.Content>
      <Tabs.Content value="usage"><TeamUsage turns={versions} scope="task" room={room} /></Tabs.Content>
      <Tabs.Content value="execution">
        {turn.jobs.filter(j => !owner || j.memberId === owner).map(job => {
          const member = turn.roster.find(m => m.id === job.memberId);
          const expanded = job.id === current;
          const tokens = jobUsage(turn, job);
          return <div key={job.id} className="team-step">
            <button className="team-row" aria-expanded={expanded} onClick={() => {
              draft.jobId = expanded ? "" : job.id;
              setChosen(draft.jobId);
              if (props.turnId !== turn.id) onSelect(turn.id);
            }}>
              <Status status={job.status} />
              <span className="team-grow"><b>{job.goal}</b><span className="team-row">
                {member && <><Portrait member={member} size={18} showName={room.showNames} />
                  <small>{memberLabel(member)}{room.showNames && " · " + member.name}</small></>}
                {tokens !== null && <small>{tokens.toLocaleString()} tokens</small>}
                {job.question && <small>待确认</small>}
              </span></span>
              {expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            </button>
            {expanded && <>
              {job.question && <AgentQuestionPanel key={job.question.id} batch={job.question} onAnswer={action =>
                act({ kind: "control", turnId: turn.id, jobId: job.id, action })} />}
              <Suspense fallback={<small>正在读取执行记录…</small>}><TeamExecution turn={turn} job={job} /></Suspense>
              {!turn.legacy && ["failed", "cancelled"].includes(job.status) && <button className="team-link" disabled={pending || busy}
                onClick={() => void act({ kind: "retry", turnId: turn.id, jobId: job.id }).catch(() => {})}><RotateCcw size={14} />重试此步骤</button>}
            </>}
          </div>;
        })}
        {turn.noteError && <p className="field-error">{turn.noteError}</p>}
        <details className="team-related">
          <summary><ChevronRight size={14} />变更记录</summary>
          {versions.map(v => <details key={v.id}>
            <summary><ChevronRight size={14} />版本 {v.planRevision} · {labels[v.status]} · {new Date(v.createdAt).toLocaleString("zh-CN")}</summary>
            <p>{v.reason || v.title || v.text}</p>
            {v.id !== turn.id && v.jobs.map(j => <Collapsible.Root key={j.id}>
              <Collapsible.Trigger className="team-row team-link"><ChevronRight size={14} />{j.goal}</Collapsible.Trigger>
              <Collapsible.Content>
                <Suspense fallback={<small>正在读取记录…</small>}><TeamExecution turn={v} job={j} /></Suspense>
              </Collapsible.Content>
            </Collapsible.Root>)}
          </details>)}
        </details>
        {related.length > 0 && <details className="team-related">
          <summary><ChevronRight size={14} />关联消息</summary>
          {related.map(m => <button key={m.id} className="team-quote team-ellipsis" onClick={() => onMessage(m.id)}>
            {m.author ? memberLabel(m.author) : "我"}　{m.body || "附件"}</button>)}
        </details>}
      </Tabs.Content>
    </Tabs.Root>
  </section>;
}

export function TeamTasks(props: Props) {
  const { tasks, turnId, onSelect, draft } = props;
  const [, setRevision] = useState(0);
  const list = useMemo(() => taskList(tasks, draft.query ?? "", draft.filter ?? ""), [tasks, draft.query, draft.filter]);
  const explicit = list.find(t => t.id === turnId || t.taskId === turnId);
  const selected = explicit ?? list[0];
  return <div className="team-task-layout" data-focus={!!explicit}>
    <TasksIndex tasks={list} selected={selected?.id} room={props.room} draft={draft} onSelect={onSelect} refresh={() => setRevision(n => n + 1)} />
    {selected ? <Record key={selected.id} {...props} turn={selected} /> : <div className="team-record" />}
  </div>;
}
