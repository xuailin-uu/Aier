import type { AiTeamDraft } from "../../../lib/ipc/bindings";
import type { TeamMember, TeamMessage, TeamRoom, TeamTurn } from "./team-api";
import { rosterLabel } from "./team-mentions";
import { publicText } from "./team-public-evidence";

export const panels = { info: "群信息", tasks: "任务记录", files: "文件", notes: "记忆" } as const;
export type RoomPanel = keyof typeof panels | "usage" | "closed";
export type TeamDraft = AiTeamDraft;

export function panelOf(value?: string | null): RoomPanel {
  return value === "usage" || value === "tasks" || value === "files" || value === "notes" || value === "info" ? value : "closed";
}

export function roomDraft(drafts: Map<string, TeamDraft>, room: TeamRoom): TeamDraft {
  const previous = drafts.get(room.id);
  if (previous && (previous.generation ?? 0) === room.generation) return previous;
  const draft: TeamDraft = {
    id: crypto.randomUUID(), text: "", mentions: [], materials: [], fileIds: [],
    generation: room.generation, bottom: true,
  };
  drafts.set(room.id, draft);
  return draft;
}

export function isActive(status: string) {
  return ["planning", "queued", "waiting", "running", "paused", "pausing", "summarizing", "cancelling"].includes(status);
}

export function isExecuting(turn: TeamTurn) {
  if (turn.legacy || turn.paused || !turn.taskId) return false;
  return turn.status === "summarizing" ||
    (turn.status === "running" && turn.jobs.some(job => job.status === "running" && !job.question));
}

type Activity = {
  id: string;
  member: TeamMember | undefined;
  position: string;
  text: string;
  detail: string;
  task: TeamTurn | undefined;
};

function progressDetail(value: string, turn: TeamTurn, showNames: boolean) {
  let text = publicText(value.trim());
  if (!showNames && text) {
    for (const member of turn.roster) {
      if (member.name.trim()) text = text.replaceAll(member.name, () => rosterLabel(member, turn.roster));
    }
  }
  return text;
}

// Only project the host snapshot. Progress never creates a message, receipt or unread entry.
export function replyProgress(turns: TeamTurn[], showNames: boolean, messages: TeamMessage[] = [], tasks = taskVersions(turns)) {
  const progress = new Map<string, Activity[]>();
  const current = new Map(tasks.map(task => [task.taskId, task]));
  const delivered = new Set<string>();
  const latest = new Map<string, string>();
  for (const message of messages) {
    if (!message.author) continue;
    latest.set(message.turnId, message.id);
    if (message.runId) delivered.add(message.runId);
  }
  for (const turn of turns) {
    if (turn.legacy || turn.paused) continue;
    const task = current.get(turn.taskId);
    if (task && task.id !== turn.id) continue;
    const anchor = latest.get(turn.id) ?? turn.sourceId;
    const add = (id: string, memberId: string | null | undefined, text: string, detail = "") => {
      const member = turn.roster.find(m => m.id === memberId);
      const rows = progress.get(anchor) ?? [];
      rows.push({
        id: turn.id + ":" + id, member, position: member ? rosterLabel(member, turn.roster) : "",
        text, detail: progressDetail(detail, turn, showNames),
        task: task && !rows.some(row => row.task === task) ? task : undefined,
      });
      progress.set(anchor, rows);
    };
    if (turn.status === "planning" || (turn.status === "running" && !turn.jobs.length)) {
      const planner = turn.roster.find(m => m.id === turn.plannerId);
      add("plan", planner?.id, planner ? "收到，我先看看。" : "正在分派…");
    } else if (turn.status === "summarizing") {
      add("summary", turn.leaderId, "正在整理大家的结果。");
    } else if (["running", "waiting", "queued"].includes(turn.status)) {
      const active = turn.jobs.filter(job => job.status === "running" || job.question);
      const jobs = active.length ? active : turn.jobs.filter(job => job.status === "queued" &&
        job.dependsOn.every(id => turn.jobs.some(j => j.id === id && j.status === "done")));
      if (!jobs.length && turn.status === "waiting") add("waiting", undefined, "正在等待前面的工作结束。");
      for (const job of jobs) {
        const running = job.status === "running";
        const attempt = job.attempts.at(-1);
        const todo = running && attempt && attempt.conversationId === job.runIds.at(-1)
          ? attempt.todos?.find(item => item.status === "in_progress") : undefined;
        const text = job.question ? "有个问题需要你确认。" : turn.taskId
          ? running ? "正在处理这一步" : "准备开始这一步"
          : running ? "正在回复…" : "准备回复…";
        const detail = todo?.content.trim() || job.goal.trim();
        add(job.id, job.memberId, text, turn.taskId && detail !== task?.title.trim() ? detail : "");
      }
    } else if (["failed", "interrupted", "partial"].includes(turn.status)) {
      const failures = turn.jobs.filter(job => ["failed", "interrupted"].includes(job.status));
      for (const job of failures) {
        const run = job.runIds.at(-1);
        if (run && delivered.has(run)) continue;
        add(job.id, job.memberId, turn.taskId ? "这一步没能完成。" : "回复中断了。",
          job.attempts.at(-1)?.agentFailureMessage?.trim() || job.reply.trim() || job.report);
      }
      if (!failures.length && !latest.has(turn.id)) {
        add("error", turn.jobs.length ? turn.leaderId : turn.plannerId,
          turn.status === "interrupted" ? "处理过程中断了。" : "这次没能完成。", turn.jobs.length ? "" : turn.summary);
      }
    }
  }
  return progress;
}

export function taskAnchors(messages: TeamMessage[]) {
  const anchors = new Map<string, string>();
  for (const message of messages) {
    for (const task of message.taskIds) {
      const key = message.turnId + ":" + task;
      if (message.author || !anchors.has(key)) anchors.set(key, message.id);
    }
  }
  return anchors;
}

export function taskVersions(turns: TeamTurn[]) {
  const latest = new Map<string, TeamTurn>();
  for (const turn of turns) {
    if (!turn.taskId || !turn.jobs.length || !turn.planRevision) continue;
    const prior = latest.get(turn.taskId);
    if (!prior || prior.planRevision < turn.planRevision) latest.set(turn.taskId, turn);
  }
  return [...latest.values()].sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}

export function timeAnchors(messages: TeamMessage[]) {
  const stamps = new Set<string>();
  const days = new Set<string>();
  let anchor: number | undefined;
  let previousDay = "";
  for (const message of messages) {
    const date = new Date(message.createdAt);
    const stamp = date.getTime();
    if (!Number.isFinite(stamp)) continue;
    const changedDay = date.toDateString() !== previousDay;
    if (changedDay) days.add(message.id);
    if (anchor === undefined || changedDay || stamp < anchor || stamp - anchor >= 5 * 60_000) {
      anchor = stamp;
      stamps.add(message.id);
    }
    previousDay = date.toDateString();
  }
  return { days, stamps };
}

export function messageTime(iso: string) {
  return new Date(iso).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit", hour12: false });
}

export function messageDay(iso: string) {
  const day = new Date(iso);
  const now = new Date();
  if (day.toDateString() === now.toDateString()) return "今天";
  now.setDate(now.getDate() - 1);
  if (day.toDateString() === now.toDateString()) return "昨天";
  return day.toLocaleDateString("zh-CN", { year: "numeric", month: "long", day: "numeric" });
}

export function replyIssues(turns: TeamTurn[]) {
  const issues = new Map<string, string>();
  for (const turn of turns) {
    if (turn.taskId || turn.legacy || !["failed", "interrupted", "partial"].includes(turn.status)) continue;
    const reasons = turn.jobs
      .filter(job => ["failed", "interrupted", "blocked"].includes(job.status))
      .map(job => job.attempts.at(-1)?.agentFailureMessage?.trim() || job.report.trim())
      .filter(Boolean);
    const fallback = turn.status === "interrupted" ? "回复中断，原消息已保留。" : "没有收到有效回复，原消息已保留。";
    const reason = publicText(reasons.join("\n") || (turn.jobs.length ? "" : turn.summary.trim()) || fallback);
    const previous = issues.get(turn.sourceId);
    issues.set(turn.sourceId, previous ? previous + "\n" + reason : reason);
  }
  return issues;
}

export function readSummary(message: TeamMessage) {
  const targets = new Set(message.targetIds);
  const seen = new Set(message.receipts.map(r => r.memberId).filter(id => targets.has(id)));
  return { total: targets.size, count: seen.size, complete: targets.size > 0 && seen.size === targets.size };
}
