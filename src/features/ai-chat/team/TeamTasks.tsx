import { CheckCheck, ChevronRight, Circle, CircleCheck, CircleX, ClipboardList, LoaderCircle, Search, X } from "lucide-react";
import { useState } from "react";
import { MessageResponse } from "../../../components/ai-elements";
import { ToggleGroup, ToggleGroupItem } from "../../../components/ui";
import { TeamRunContext } from "../TeamRunContext";
import { AgentFileChanges } from "../AgentDiffPopover";
import { AgentExecution } from "../AgentThinking";
import { AgentQuestionPanel } from "../AgentQuestionPanel";
import type { TeamJob, TeamTurn } from "./team-api";
import { Portrait, type TeamControls } from "./TeamDirectory";

type TurnControls = Pick<TeamControls, "act" | "pending"> & { turn: TeamTurn };
type OpenPanel = (turnId: string, jobId?: string) => void;
const modes: Record<string, string> = { dispatch: "主控协调", selected: "指定成员", discuss: "全员讨论" };
const states: Record<string, string> = {
  planning: "正在判断分工", queued: "等待执行", waiting: "待接单", running: "执行中", done: "已完成",
  failed: "失败", cancelled: "已取消", cancelling: "取消中", blocked: "等待协调", clarify: "需要补充信息",
  partial: "部分完成", summarizing: "正在汇总",
};
export const isActive = (status: string) => ["planning", "queued", "waiting", "running", "summarizing", "cancelling"].includes(status);

function jobLabel(job: TeamJob) {
  return job.question ? "待确认" : states[job.status] ?? job.status;
}

function TaskList({ turn, onOpen }: { turn: TeamTurn; onOpen: OpenPanel }) {
  const completed = turn.jobs.filter(j => j.status === "done").length;
  return <div className="team-plan">
    <button className="team-row" type="button" onClick={() => onOpen(turn.id)}>
      <ClipboardList size={14} /><strong className="team-grow">{turn.mode === "discuss" ? "发言进度" : "任务进度"}</strong>
      {completed} / {turn.jobs.length}<ChevronRight size={14} />
    </button>
    <progress max={turn.jobs.length} value={completed} aria-label="协作进度" />
    {turn.jobs.map(job => {
      const Icon = job.status === "done" ? CircleCheck : job.status === "failed" ? CircleX : job.status === "running" ? LoaderCircle : Circle;
      return <button key={job.id} className="team-row" data-status={job.status} title={job.goal}
        onClick={() => onOpen(turn.id, job.id)}>
        <Icon size={14} className={job.status === "running" ? "is-spinning" : ""} />
        <span className="team-grow team-ellipsis">{job.goal}</span>
        <small>{turn.roster.find(member => member.id === job.memberId)?.name}</small>
        <small>{jobLabel(job)}</small>
      </button>;
    })}
  </div>;
}

function JobActions({ turn, job, pending, act }: TurnControls & { job: TeamJob }) {
  const target = { turnId: turn.id, jobId: job.id };
  if (job.question) return <>
    <strong>{turn.roster.find(m => m.id === job.memberId)?.name} · {job.goal}</strong>
    <AgentQuestionPanel batch={job.question} key={job.question.id}
      onAnswer={action => act({ kind: "control", ...target, action })} />
  </>;
  const manual = job.status === "waiting";
  if (!manual && !["failed", "cancelled"].includes(job.status)) return null;
  return <button className="team-link" disabled={pending}
    onClick={() => void act({ kind: manual ? "accept" : "retry", ...target }).catch(() => {})}>
    {turn.roster.find(m => m.id === job.memberId)?.name} · {manual ? "接单" : "重试任务"}
  </button>;
}

export function TeamReceipt({ turn, onOpen, pending, act, onReply }: TurnControls & { onOpen: OpenPanel; onReply?: (turn: TeamTurn) => void }) {
  const active = isActive(turn.status);
  const recipients = turn.roster.filter(m => turn.jobs.some(j => j.memberId === m.id)).map(m => m.name);
  const controls = { turn, pending, act };
  return <article className="team-turn">
    <div className="team-bubble">{turn.text}</div>
    {turn.materials.map((material, i) => {
      const split = material.indexOf("\n");
      return <details key={i} className="team-material">
        <summary>{split < 0 ? "附件" : material.slice(0, split)}</summary>
        <pre>{material.slice(split + 1)}</pre>
      </details>;
    })}
    <div className="team-row">
      <small className="team-grow">{modes[turn.mode]} {states[turn.status] ?? turn.status}</small>
      <time dateTime={turn.createdAt}>{new Date(turn.createdAt).toLocaleString("zh-CN", {dateStyle: "short", timeStyle: "short"})}</time>
      {active && <button className="team-link" disabled={pending || turn.status === "cancelling"}
        onClick={() => void act({ kind: "cancel", turnId: turn.id }).catch(() => {})}>停止</button>}
      {!turn.jobs.length && ["failed", "cancelled"].includes(turn.status) && <button className="team-link" disabled={pending}
        onClick={() => void act({ kind: "retry", turnId: turn.id, jobId: "" }).catch(() => {})}>重试分工</button>}
    </div>
    {turn.reason && <details className="team-reason">
      <summary>{recipients.join("、") || "识别依据"}</summary><p>{turn.reason}</p>
    </details>}
    {!!turn.jobs.length && <TaskList turn={turn} onOpen={onOpen} />}
    {turn.jobs.map(job => {
      const member = turn.roster.find(m => m.id === job.memberId);
      return <div key={job.id}>
        {turn.mode === "discuss" && member && job.status === "done" && job.report && <div className="team-speech">
          <button className="team-row" onClick={() => onOpen(turn.id, job.id)}>
            <Portrait member={member} /><strong>{member.name}</strong><ChevronRight size={14} />
          </button>
          <MessageResponse>{job.report}</MessageResponse>
        </div>}
        <JobActions {...controls} job={job} />
      </div>;
    })}
    {turn.summary && <div className="team-summary"><MessageResponse>{turn.summary}</MessageResponse></div>}
    {turn.status === "clarify" && onReply && <button className="team-link" type="button" disabled={pending}
      onClick={() => onReply(turn)}>补充说明</button>}
    {turn.unread && <button className="team-link" disabled={pending}
      onClick={() => void act({ kind: "read", turnId: turn.id }).catch(() => {})}>
      <CheckCheck size={14} />确认接收
    </button>}
  </article>;
}

function Execution({ turn, job }: { turn: TeamTurn; job: TeamJob }) {
  const member = turn.roster.find(m => m.id === job.memberId);
  return <section className="team-execution">
    <div className="team-row">
      {member && <Portrait member={member} />}<strong className="team-grow">{member?.name}</strong>
      <small>{jobLabel(job)}</small>
    </div>
    <h3>{job.goal}</h3>
    {job.acceptance && <p>验收条件 · {job.acceptance}</p>}
    {!!job.dependsOn.length && <p>依赖 · {job.dependsOn.map(id => turn.jobs.find(j => j.id === id)?.goal).join("、")}</p>}
    {job.report && <MessageResponse>{job.report}</MessageResponse>}
    {job.proof && <p>依据 · {job.proof}</p>}
    {job.attempts.map((message, i) => <section key={message.id}>
      <strong>执行记录 · 第 {i + 1} 次</strong>
      <div><small>{new Date(message.createdAt).toLocaleString("zh-CN")} · 输入 {message.usage.inputTokens ?? "未知"} / 输出 {message.usage.outputTokens ?? "未知"} token</small></div>
      {message.agentFailureMessage && <p className="field-error">{message.agentFailureMessage}</p>}
      <TeamRunContext.Provider value={true}>
        <AgentExecution calls={message.toolCalls} content={message.content} status={message.status}
          imageOwner={{ conversationId: message.conversationId, messageId: message.id }}
          createdAt={message.createdAt} updatedAt={message.updatedAt} />
        <AgentFileChanges conversationId={message.conversationId} messageId={message.id} calls={message.toolCalls} />
      </TeamRunContext.Provider>
      {!message.toolCalls.length && !message.content && <small>等待执行回执</small>}
    </section>)}
  </section>;
}

export function TeamTasks({ turns, turn, jobId, onOpen, onClose }: {
  turns: TeamTurn[]; turn: TeamTurn; jobId: string | undefined; onOpen: OpenPanel; onClose: () => void;
}) {
  const [search, setSearch] = useState("");
  const job = turn.jobs.find(j => j.id === jobId);
  const keyword = search.trim().toLowerCase();
  const filtered = turns.filter(t => [t.text, t.summary, ...t.jobs.map(j => j.goal)]
    .some(field => field.toLowerCase().includes(keyword)));
  return <aside className="team-float team-tasks" aria-label="任务记录">
    <header className="team-row">
      <strong className="team-grow">任务记录</strong>
      <button className="icon-button" aria-label="关闭任务记录" onClick={onClose}><X size={16} /></button>
    </header>
    <div className="team-task-panes">
      <section className="team-task-list">
        <label className="search-field"><Search size={14} />
          <input aria-label="搜索任务" placeholder="搜索任务" value={search} onChange={e => setSearch(e.target.value)} />
        </label>
        <nav className="team-scroll" aria-label="历史任务">
          {!filtered.length && <p className="team-empty">没有匹配项</p>}
          {filtered.reverse().map(t => <button key={t.id} onClick={() => onOpen(t.id)} title={t.text} aria-current={t.id === turn.id}>
            <span>{t.text}</span><small>{states[t.status] ?? t.status} · {t.jobs.length} 项</small>
          </button>)}
        </nav>
      </section>
      <div className="team-task-detail">
        <ToggleGroup type="single" aria-label="任务详情" value={job ? "job:" + job.id : "all"}
          onValueChange={id => { if (id) onOpen(turn.id, id === "all" ? undefined : id.slice(4)); }}>
          <ToggleGroupItem value="all">任务面板</ToggleGroupItem>
          {turn.jobs.map(j => {
            const member = turn.roster.find(m => m.id === j.memberId);
            return member && <ToggleGroupItem key={j.id} value={"job:" + j.id} title={j.goal}>
              <Portrait member={member} />{member.name}
            </ToggleGroupItem>;
          })}
        </ToggleGroup>
        <div className="team-scroll" key={job?.id ?? turn.id}>
          {job ? <Execution turn={turn} job={job} /> : <>
            <p>{turn.text}</p>
            <small>{modes[turn.mode]} {states[turn.status]} · {turn.reason}</small>
            {!!turn.jobs.length && <TaskList turn={turn} onOpen={onOpen} />}
            {turn.summary && <MessageResponse>{turn.summary}</MessageResponse>}
          </>}
        </div>
      </div>
    </div>
  </aside>;
}
