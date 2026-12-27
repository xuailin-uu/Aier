import { useRunEvidence } from "./TeamRunContext";
import { AgentImageOwner, AgentImageStrip, toolPictures, type AgentPicture, type ImageOwner } from "./AgentImageStrip";
import { AgentActivityIcon, ImageScanningStatus } from "./AgentActivityIcon";
import {
  ChevronLeft,
  ChevronRight,
  RotateCw,
  CirclePause,
  CircleStop,
  Wifi,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import { SubagentAvatar } from "../../components/ai-elements/SubagentAvatar";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { TextEntryDialog } from "../../components/ui/TextEntryDialog";
import { branchQueryKey, branchStates, acceptsMail, useSubagentRuns } from "./subagent-runs";
import { lazy, Suspense, useEffect, useMemo, useState, type ReactNode } from "react";

import type { AgentProcessDisplay } from "../../stores/agent-process-display";
import { agentFileIcon } from "./agent-file-icons";
import { planModeMarkdown } from "./composer-commands";
import { JsonCode, MessageAction, MessageResponse, Shimmer } from "../../components/ai-elements";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { commands, type AiChatMessage, type AiSubagentOperation, type AgentOutputRef, type AgentReplySurface, type AgentToolCall, type AiChatMessageStatus, type AiChatTaskStatus, type AiChatWebSearchStatus } from "../../lib/ipc/bindings";
import {
  formatToolPayload,
  buildAgentExecutionLayout,
  subagentToolRows,
  currentStageLabel,
  summarizeOperations,
  type AgentExecutionStage,
  type ToolStageModel,
  type AgentActivityIconName,
} from "./agent-execution-model";
import {
  formatProcessingDuration,
  formatToolDuration,
  resolveToolDurationMs,
} from "./message-time";

import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { planningLabel, type ReasoningSegment } from "./reasoning-stream";

const AgentBasicSurface = lazy(() => import("./AgentBasicSurface"));

export function isGptModel(modelId?: string) {
  return /gpt/i.test(modelId ?? "");
}

export function ReasoningText({ text, draft }: { text: string; draft: boolean }) {
  if (!text.trim()) return null;
  if (draft) return (
    <span className="ai-chat-agent-current-stage" data-status="thinking" role="status">
      <Shimmer as="span" className="ai-chat-thinking">{stripUserSkillPrefix(planningLabel(text)) || "正在思考"}</Shimmer>
    </span>
  );
  return <div className="ai-chat-reasoning" aria-label="思考过程">{stripUserSkillPrefix(text)}</div>;
}

type AgentExecutionProps = {
  reasoning?: string | undefined;
  reasoningSegments?: readonly ReasoningSegment[] | undefined;
  replySurfaces?: readonly AgentReplySurface[] | undefined;
  onUiAction?: ((text: string) => void) | undefined;
  draft?: string | undefined;
  imageOwner?: ImageOwner;
  segment?: "beforeSteering" | "afterSteering" | undefined;
  display?: AgentProcessDisplay;
  terminalStatusInToolbar?: boolean;
  reconnectAttempt?: number | undefined;
  scanningImage?: boolean;
  preparingSsh?: boolean;
  webSearchStatus?: AiChatWebSearchStatus | undefined;
  calls: AgentToolCall[];
  content: string;
  status: AiChatMessageStatus;
  taskStatus?: AiChatTaskStatus | undefined;
  startedAt?: number | undefined;
  createdAt?: string | undefined;
  updatedAt?: string | undefined;
};

function useProcessingNow(running: boolean): number {
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [running]);

  return now;
}

function ProcessingDuration({ duration }: { duration: string | null }) {
  if (duration === null) return null;
  return (
    <p className="ai-chat-agent-thinking__duration" role="timer" aria-live="off">
      {duration}
    </p>
  );
}

function ToolPayload({ label, value, meta }: {
  label: string; value: string; meta?: ReactNode;
}) {
  const payload = useMemo(() => formatToolPayload(value), [value]);
  return (
    <section aria-label={label} className="ai-chat-agent-tool__payload">
      <div className="ai-chat-agent-tool__payload-header">
        <span>{label}</span>{meta}
      </div>
      {payload.language === "json" ? <JsonCode>{payload.content}</JsonCode> : <pre>{payload.content}</pre>}
    </section>
  );
}

function PagedToolOutput({ reference, meta }: {
  reference: AgentOutputRef; meta: ReactNode;
}) {
  const evidence = useRunEvidence();
  const [page, setPage] = useState(0);
  const result = useQuery({
    queryKey: [evidence.key("ai-tool-output"), reference, page],
    queryFn: () => commandData(evidence.output(reference, page)),
    gcTime: 0, staleTime: Infinity, retry: false, refetchOnWindowFocus: false,
  });
  return (
    <section aria-label="工具结果" className="ai-chat-agent-tool__payload">
      <div className="ai-chat-agent-tool__payload-header">
        <span>结果 · {page + 1} / {reference.pages}</span>
        <MessageAction tooltip="上一段" disabled={page === 0} onClick={() => setPage(page - 1)}>
          <ChevronLeft aria-hidden="true" size={14} />
        </MessageAction>
        <MessageAction tooltip="下一段" disabled={page + 1 >= reference.pages} onClick={() => setPage(page + 1)}>
          <ChevronRight aria-hidden="true" size={14} />
        </MessageAction>
        {meta}
      </div>
      {result.isError ? <>
        <p role="alert">{stripUserSkillPrefix(errorMessage(result.error))}</p>
        <MessageAction tooltip="重新读取" onClick={() => void result.refetch()}><RotateCw aria-hidden="true" size={14} /></MessageAction>
      </> : reference.isJson && result.data !== undefined ? <JsonCode>{result.data}</JsonCode> : <pre aria-busy={result.isPending}>{stripUserSkillPrefix(result.data ?? "正在读取…")}</pre>}
    </section>
  );
}

function ToolDetails({ tool, now }: { tool: ToolStageModel; now: number }) {
  const pictures = toolPictures(tool);
  if (pictures.length) return <AgentImageStrip items={pictures} />;
  const { call, displayArguments } = tool;
  const durationMs = resolveToolDurationMs({
    startedAtMs: call.startedAtMs,
    durationMs: call.durationMs,
    running: call.status === "running",
    now,
  });
  const statusLabel = {
    running: "执行中", completed: "执行成功", failed: "执行失败", interrupted: "已中断",
  }[call.status];
  const meta = (
    <span className="ai-chat-agent-tool__metadata" data-status={call.status}>
      {call.status === "completed" && <AgentActivityIcon name="approved" />}
      {call.status === "failed" && <AgentActivityIcon name="denied" />}
      <span>{statusLabel}</span>
      <span>耗时 {durationMs === null ? "未记录" : formatToolDuration(durationMs)}</span>
    </span>
  );
  const providerSearch = call.name === "web_search" && call.id.startsWith("activity:");
  const output = call.output ?? (providerSearch && call.status !== "running" ? "供应商未返回搜索结果明细。" : null);
  const args = providerSearch && call.arguments === "{}" ? "尚无搜索参数记录。" : displayArguments ?? call.arguments;
  const hasResult = call.outputRef != null || output !== null;
  return (
    <>
      <ToolPayload label="参数" value={args} meta={!hasResult && meta} />
      {call.outputRef
        ? <PagedToolOutput key={JSON.stringify(call.outputRef)} reference={call.outputRef} meta={meta} />
        : output !== null && <ToolPayload label="结果" value={output} meta={meta} />}
    </>
  );
}

const subagentStatuses = {
  running: "执行中", completed: "已完成", failed: "失败", interrupted: "已中断",
};

function ToolTrigger({ icon, label, running, pulse, command, file, isGroupItem, subagent, compact }: {
  icon: AgentActivityIconName; label: string; running: boolean; pulse: string | undefined;
  command: string | undefined; file: ToolStageModel["file"]; isGroupItem: boolean;
  compact?: boolean;
  subagent?: { id: string; status: AgentToolCall["status"]; spawned: boolean } | undefined;
}) {
  const fileIcon = file && agentFileIcon(file.name);
  const text = stripUserSkillPrefix(file?.name ?? label);
  const title = subagent ? label : file?.path ?? command;
  const showLabel = !command || !isGroupItem;
  const commandLine = command && stripUserSkillPrefix(command.trim().replace(/[\r\n\u2028\u2029]+/g, " "));
  const accessibleLabel = commandLine ? `${label} ${commandLine}` : file ? label : undefined;
  return (
    <Collapsible.Trigger
      className="ai-chat-agent-tool__trigger"
      data-compact={compact || undefined}
      data-command={command ? (isGroupItem ? "row" : "summary") : undefined}
      title={title && stripUserSkillPrefix(title)}
      data-subagent={subagent ? "" : undefined}
      aria-label={!compact && accessibleLabel ? stripUserSkillPrefix(accessibleLabel) : undefined}
    >
      {subagent
        ? <SubagentAvatar id={subagent.id} />
        : fileIcon
        ? <fileIcon.Icon aria-hidden="true" className="ai-chat-agent-file-icon ai-chat-agent-tool__file-icon"
            color={fileIcon.color} style={{ color: fileIcon.color }} />
        : <AgentActivityIcon name={icon} playing={running} pulse={pulse} />}
      {showLabel && (running
        ? <Shimmer as="span" className="ai-chat-agent-stage__label">{text}</Shimmer>
        : <span className="ai-chat-agent-stage__label">{text}</span>)}
      {subagent && <span className="ai-chat-agent-tool__subagent-status" data-status={subagent.status}>
        {subagent.spawned && subagent.status === "completed" ? "已创建" : subagentStatuses[subagent.status]}
      </span>}
      {commandLine && <code className="ai-chat-agent-tool__command" dir="ltr">{commandLine}</code>}
      <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
    </Collapsible.Trigger>
  );
}

type OperationGroup = Extract<AgentExecutionStage, { kind: "operations" }>;

function toolPulse({ call }: ToolStageModel, live: boolean) {
  if (!live) return undefined;
  const recent = call.startedAtMs !== null && call.durationMs !== null
    && Date.now() - call.startedAtMs - call.durationMs < 1000;
  return call.status === "running" || recent ? call.id : undefined;
}

// Preserve operation order, including failures and nested calls, grouping only adjacent pictures.
function ToolRows({ tools, live, now, nested = false }: {
  tools: ToolStageModel[]; live: boolean; now: number; nested?: boolean;
}) {
  const rows: ReactNode[] = [];
  let pictures: AgentPicture[] = [];
  const flush = () => {
    if (pictures.length) rows.push(<AgentImageStrip key={"images-" + pictures[0]?.id} items={pictures} />);
    pictures = [];
  };
  for (const tool of tools) {
    const items = toolPictures(tool);
    if (items.length) pictures.push(...items);
    else {
      flush();
      rows.push(<ToolStage key={tool.call.id} stage={tool} live={live} now={now} isGroupItem={nested}
        groupItemLabel={nested ? tool.mcpNames?.tool : undefined} />);
    }
  }
  flush();
  return rows;
}

function ToolStage({ stage, now, live, isGroupItem = false, groupItemLabel }: {
  stage: ToolStageModel | OperationGroup; now: number; live: boolean; isGroupItem?: boolean; groupItemLabel?: string | undefined;
}) {
  const tools = stage.kind === "operations" ? stage.tools : [stage];
  const active = live ? tools.find(tool => tool.call.status === "running") : undefined;
  const latest = stage.kind === "tool" ? stage : stage.tools.at(-1) ?? stage.tools[0];
  const displayed = active ?? latest;
  const delegation = displayed.delegation;
  let label = delegation ? `${delegation.title} · ${delegation.objective}` : groupItemLabel ?? active?.runningLabel ?? latest.label;
  if (stage.kind === "operations") {
    label = summarizeOperations(stage.tools, live);
    if (tools.some(tool => tool.call.status === "interrupted")) label += " · 有中断记录";
  }
  return (
    <Collapsible.Root className="ai-chat-agent-tool"
      {...(displayed.icon === "image-scanning" && displayed.call.name !== "analyze_image" ? { defaultOpen: true } : {})}>
      <ToolTrigger icon={displayed.icon} label={label} running={!!active} pulse={toolPulse(displayed, live)}
        command={displayed.command} file={isGroupItem ? displayed.file : undefined} isGroupItem={isGroupItem}
        subagent={delegation ? { id: displayed.call.id, status: displayed.call.status, spawned: !!delegation.mode } : undefined} />
      <Collapsible.Content className={stage.kind === "operations" ? "ai-chat-agent-tool__children" : "ai-chat-agent-tool__content"}>
        {stage.kind === "operations"
          ? <ToolRows tools={stage.tools} live={live} now={now} nested />
          : <>
              {!!delegation?.tools.length && <div className="ai-chat-agent-tool__children">
                {<ToolRows tools={delegation.tools} live={live} now={now} nested />}
              </div>}
              <ToolDetails tool={stage} now={now} />
            </>}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function lastRunningTool(tools: ToolStageModel[]) {
  for (let index = tools.length - 1; index >= 0; index--) {
    const tool = tools[index];
    if (tool?.call.status === "running") return tool;
  }
  return undefined;
}

function CompactToolRun({ tools, live, now }: {
  tools: ToolStageModel[]; live: boolean; now: number;
}) {
  const latest = tools.at(-1);
  if (!latest) return null;
  const directDetails = tools.length === 1 && (latest.command !== undefined || latest.call.name === "skills");
  // Parallel calls can finish out of order. Show the newest call that is still running.
  const active = live ? lastRunningTool(tools) : undefined;
  const parent = active ?? latest;
  const childTools = active?.delegation?.tools;
  const tool = (childTools && lastRunningTool(childTools)) ?? childTools?.at(-1) ?? parent;
  const running = live && tool.call.status === "running";
  const label = tool.delegation ? `${tool.delegation.title} · ${tool.delegation.objective}`
    : running ? tool.runningLabel : tool.label;
  return (
    <Collapsible.Root className="ai-chat-agent-tool">
      <ToolTrigger compact icon={tool.icon} label={label} running={running}
        pulse={toolPulse(tool, live)} command={tool.command} file={undefined} isGroupItem={false}
        subagent={tool.delegation ? { id: tool.call.id, status: tool.call.status, spawned: !!tool.delegation.mode } : undefined} />
      <Collapsible.Content className={directDetails ? "ai-chat-agent-tool__content" : "ai-chat-agent-tool__children"}>
        {directDetails ? <ToolDetails tool={latest} now={now} />
          : <ToolRows tools={tools} live={live} now={now} />}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function CurrentStage({ stage }: {
  stage: Extract<AgentExecutionStage, { kind: "current" }>;
}) {
  const label = currentStageLabel(stage);
  const pending = stage.state === "starting" || stage.state === "thinking" || stage.state === "pausing" || stage.state === "cancelling";
  const StatusIcon = stage.state === "cancelled" ? CircleStop : CirclePause;
  return (
    <span className="ai-chat-agent-current-stage" data-status={stage.state === "failed" ? "paused" : stage.state} role="status">
      {pending ? (
        <Shimmer as="span" className="ai-chat-thinking">{label}</Shimmer>
      ) : (
        <>
          <StatusIcon aria-hidden="true" className="ai-chat-agent-stage__status" size={14} />
          <span>{label}</span>
        </>
      )}
    </span>
  );
}

function ExecutionStages({ stages, streaming, animateText, now, compact, onUiAction }: {
  stages: AgentExecutionStage[];
  streaming: boolean;
  animateText: boolean;
  now: number;
  compact: boolean;
  onUiAction?: ((text: string) => void) | undefined;
}) {
  const rows: ReactNode[] = [];
  let tools: ToolStageModel[] = [];
  const finishRun = () => {
    const first = tools[0];
    if (first) {
      rows.push(<CompactToolRun key={`run-${first.call.id}`} tools={tools} live={streaming} now={now} />);
      tools = [];
    }
  };

  for (const [index, stage] of stages.entries()) {
    if (stage.kind === "text") {
      finishRun();
      rows.push(
        <div className="ai-chat-agent-thinking__text" key={`text-${index}`}>
          <MessageResponse isAnimating={animateText && index === stages.length - 1}>
            {planModeMarkdown(stage.content)}
          </MessageResponse>
        </div>,
      );
    } else if (stage.kind === "surface") {
      finishRun();
      const surface = stage.item.surface;
      rows.push(
        <Suspense key={surface.createSurface.surfaceId} fallback={<p role="status">正在加载交互式界面…</p>}>
          <AgentBasicSurface message={surface} onUiAction={onUiAction} />
        </Suspense>,
      );
    } else if (stage.kind === "reasoning") {
      finishRun();
      rows.push(
        <ReasoningText
          key={`reasoning-${stage.id}`}
          text={stage.content}
          draft={false}
        />,
      );
    } else if (stage.kind === "current") {
      finishRun();
      rows.push(<CurrentStage key="current" stage={stage} />);
    } else if (compact) {
      if (stage.kind === "tool") tools.push(stage);
      else tools.push(...stage.tools);
    } else {
      const first = stage.kind === "tool" ? stage : stage.tools[0];
      rows.push(<ToolStage key={`tool-${first.call.id}`} now={now} stage={stage} live={streaming} />);
    }
  }
  finishRun();
  return <div className="ai-chat-agent-thinking__content">{rows}</div>;
}

function AgentResult({ content, streaming }: { content: string; streaming: boolean }) {
  const result = planModeMarkdown(content);
  if (!result.trim()) return null;
  return (
    <section aria-label="最终结果" className="ai-chat-agent-result">
      <MessageResponse isAnimating={streaming}>{result}</MessageResponse>
    </section>
  );
}

type BranchPanelProps = {
  conversationId: string;
  messages: readonly AiChatMessage[];
  archived: AgentToolCall[];
  wakeSubagent: (conversationId: string, id: string, runId: string) => void;
};

function BranchExecution({ stage, conversationId, messages, archived, wakeSubagent }: BranchPanelProps & { stage: ToolStageModel }) {
  const [selected, select] = useState<string>();
  const [entry, setEntry] = useState<{ kind: "send" | "followup"; key: string; runId: string }>();
  const client = useQueryClient();
  const query = useSubagentRuns(conversationId, true);
  const rounds = query.data?.get(stage.call.id) ?? [];
  const run = rounds.find(item => item.runId === selected) ?? rounds.find(item => item.state === "running") ?? rounds.at(-1);
  const live = run?.state === "running";
  const now = useProcessingNow(live);
  const mutation = useMutation({
    retry: false,
    mutationFn: async (operation: Exclude<AiSubagentOperation, { action: "list" }>) => {
      const reply = await commandData(commands.controlAiSubagent(conversationId, operation));
      if (reply.kind !== "accepted") throw new Error("未收到子智能体的操作回执");
      if (operation.action === "followup" && reply.runId && !reply.parentActive) {
        try { wakeSubagent(conversationId, operation.id, reply.runId); }
        catch (error) { toast.warning("任务已排队，尚未唤醒会话", { description: errorMessage(error) }); }
      }
      return reply;
    },
    onSuccess: (reply, operation) => {
      setEntry(undefined);
      if (operation.action === "followup" && reply.runId) select(reply.runId);
      if (operation.action === "send") toast.success("补充消息已加入该轮信箱");
    },
    onError: error => toast.error(errorMessage(error)),
    onSettled: () => client.invalidateQueries({ queryKey: branchQueryKey(conversationId) }),
  });
  const refresh = <MessageAction tooltip="刷新执行记录" disabled={query.isFetching}
    onClick={() => void query.refetch()}><RotateCw size={14} aria-hidden="true" /></MessageAction>;
  if (!run) {
    return <div className="ai-chat-subagent-execution system-scroll-surface">
      <p role="status">{query.isPending ? "正在加载分支记录…" : query.isError ? errorMessage(query.error) : "暂未找到该分支的执行记录。"} {refresh}</p>
      <ToolDetails tool={stage} now={now} />
    </div>;
  }
  const pos = rounds.indexOf(run);
  const canSend = acceptsMail(run.state);
  const pending = mutation.isPending || query.isError;
  const tools = run.parentCallId === stage.call.id ? stage.delegation?.tools ?? []
    : subagentToolRows(messages, conversationId, run.parentCallId, archived);
  return <div className="ai-chat-subagent-execution system-scroll-surface">
    <header>
      <SubagentAvatar id={stage.call.id} size={22} />
      <h2>{stage.delegation?.title}</h2>
      <span role="status">{branchStates[run.state]}</span>
    </header>
    <p data-selectable-text>{stripUserSkillPrefix(run.description)}</p>
    <div>
      {stage.delegation?.mode === "fork" ? "继承上下文" : "独立上下文"}
      <MessageAction tooltip="上一轮" disabled={pos <= 0} onClick={() => select(rounds[pos - 1]?.runId)}>
        <ChevronLeft size={14} aria-hidden="true" />
      </MessageAction>
      第 {run.ordinal} 轮 / 共 {rounds.length} 轮
      <MessageAction tooltip="下一轮" disabled={pos + 1 >= rounds.length} onClick={() => select(rounds[pos + 1]?.runId)}>
        <ChevronRight size={14} aria-hidden="true" />
      </MessageAction>
      {refresh}
    </div>
    {query.isError && <p role="alert">记录已过期，请刷新。{errorMessage(query.error)}</p>}
    <div role="group" aria-label="子智能体操作">
      <button type="button" className="button button--quiet" disabled={pending || !canSend}
        onClick={() => setEntry({ kind: "send", runId: run.runId, key: crypto.randomUUID() })}>补充消息</button>
      <button type="button" className="button button--quiet" disabled={pending || run.state === "cancelling"}
        onClick={() => setEntry({ kind: "followup", runId: run.runId, key: crypto.randomUUID() })}>追加任务</button>
      <button type="button" className="button button--quiet" disabled={pending || (!canSend && run.state !== "paused")}
        onClick={() => mutation.mutate({ action: "interrupt", operationId: crypto.randomUUID(), id: run.id, runId: run.runId })}>中断本轮</button>
    </div>
    {entry && <TextEntryDialog open pending={mutation.isPending} title={entry.kind === "send" ? "补充消息" : "追加任务"}
      label={entry.kind === "send" ? "向当前轮次发送补充信息"
        : rounds.some(item => item.state === "paused") ? "继续已暂停的轮次，并新建一轮任务" : "沿用该分支历史，新建一轮任务"}
      confirmLabel={entry.kind === "send" ? "发送" : "追加"}
      onOpenChange={open => { if (!open) setEntry(undefined); }}
      onConfirm={text => mutation.mutate(entry.kind === "send"
        ? { action: "send", operationId: entry.key, id: run.id, runId: entry.runId, text }
        : { action: "followup", operationId: entry.key, id: run.id, prompt: text })} />}
    {rounds.some(item => item.state === "paused") && <p role="status">前一轮未成功完成。追加任务会继续已暂停的轮次。</p>}
    <ToolRows tools={tools} live={live} now={now} nested />
    {run.result && <ToolPayload label="本轮结果" value={run.result} />}
  </div>;
}

export function SubagentExecution({ calls, status, callId, conversationId, messages, archived = [], wakeSubagent }: Partial<BranchPanelProps> & {
  calls: AgentToolCall[];
  status: AiChatMessageStatus;
  callId: string;
}) {
  const stage = useMemo(() =>
    buildAgentExecutionLayout(calls, "", status).stages.find(
      (stage): stage is ToolStageModel => stage.kind === "tool" && stage.call.id === callId,
    ), [calls, status, callId]);
  const live = status === "streaming" && stage?.call.status === "running";
  const now = useProcessingNow(live);
  if (!stage?.delegation) {
    return <p className="ai-project-panel__message" role="status">没有找到该子智能体的执行记录。</p>;
  }
  if (stage.delegation.mode && conversationId && messages && wakeSubagent) {
    return <BranchExecution stage={stage} conversationId={conversationId} messages={messages} archived={archived} wakeSubagent={wakeSubagent} />;
  }
  return <div className="ai-chat-subagent-execution system-scroll-surface">
    <header>
      <SubagentAvatar id={callId} size={22} />
      <h2>{stage.delegation.title}</h2>
      <span>{stage.delegation.mode && stage.call.status === "completed" ? "已创建" : subagentStatuses[stage.call.status]}</span>
    </header>
    <p data-selectable-text>{stripUserSkillPrefix(stage.delegation.objective)}</p>
    <ToolRows tools={stage.delegation.tools} live={live} now={now} nested />
    <ToolDetails tool={stage} now={now} />
  </div>;
}

export function AgentExecution({
  draft,
  reasoning,
  reasoningSegments,
  replySurfaces,
  onUiAction,
  imageOwner,
  segment,
  display = "detailed",
  reconnectAttempt,
  scanningImage = false,
  preparingSsh = false,
  webSearchStatus,
  calls,
  terminalStatusInToolbar = false,
  content,
  status,
  taskStatus,
  startedAt,
  createdAt,
  updatedAt,
}: AgentExecutionProps) {
  const beforeSteering = segment === "beforeSteering";
  const running = status === "streaming";
  const now = useProcessingNow(running && (!beforeSteering || calls.some(call => call.status === "running")));
  const duration = formatProcessingDuration({
    liveStartedAt: startedAt,
    createdAt,
    updatedAt,
    running,
    now,
  });
  const durationLabel = beforeSteering || duration === null ? null : `${running ? "已处理" : "用时"} ${duration}`;
  const effectiveReasoningSegments = useMemo<readonly ReasoningSegment[]>(() => {
    if (beforeSteering) return [];
    if (reasoningSegments?.length) return reasoningSegments.filter(seg => seg.raw.trim().length > 0);
    if (reasoning?.trim()) {
      return [{ id: "r-0", raw: reasoning, toolCount: Number.POSITIVE_INFINITY, textOffsetUtf16: Number.POSITIVE_INFINITY }];
    }
    return [];
  }, [beforeSteering, reasoningSegments, reasoning]);
  const { stages, result } = useMemo(
    () => buildAgentExecutionLayout(calls, content, status, taskStatus, effectiveReasoningSegments, replySurfaces),
    [calls, content, status, taskStatus, effectiveReasoningSegments, replySurfaces],
  );

  const reconnecting = running && !preparingSsh && !!reconnectAttempt && (!taskStatus || taskStatus === "running");
  const searchingWeb = webSearchStatus === "searching";
  const initialImage = scanningImage && !preparingSsh && !searchingWeb && !reconnecting && running
    && (!taskStatus || taskStatus === "running") && !content.trim()
    && calls.every(call => call.name === "read_memory" && call.status === "completed");
  const progressing = running && (!taskStatus || taskStatus === "running");
  const liveLabel = preparingSsh ? "正在准备 SSH 命令" : draft;
  const showDraft = progressing && !beforeSteering && !!liveLabel?.trim();
  const hasReasoning = effectiveReasoningSegments.length > 0;
  const visibleStages = stages.flatMap((stage): AgentExecutionStage[] => {
    if (stage.kind !== "current") return [stage];
    if (beforeSteering || reconnecting) return [];
    if (terminalStatusInToolbar && (stage.state === "failed" || stage.state === "cancelled")) return [];
    if ((showDraft || hasReasoning || searchingWeb || initialImage) && (stage.state === "starting" || stage.state === "thinking")) return [];
    if (stage.state === "starting" && (draft !== undefined || webSearchStatus || segment === "afterSteering")) return [{ kind: "current", state: "thinking" }];
    return [stage];
  });
  const compact = display === "compact";
  const trailingStatus = initialImage && !showDraft && !hasReasoning ? <ImageScanningStatus key="image" /> : reconnecting ? (
    <span key="reconnect" className="ai-chat-agent-current-stage" role="status">
      <Wifi aria-hidden="true" size={14} />
      <span>正在重连（第 {reconnectAttempt} 次）</span>
    </span>
  ) : null;
  const completed = status === "completed";
  const showInline = !completed || hasReasoning || !!replySurfaces?.length;
  const execution = <ExecutionStages now={now}
    stages={visibleStages}
    streaming={progressing} animateText={progressing && !beforeSteering}
    compact={compact} onUiAction={onUiAction} />;
  return (
    <AgentImageOwner.Provider value={imageOwner}>
    <section aria-label="任务执行" className="ai-chat-agent-thinking">
      {!showInline ? (visibleStages.length > 0 || hasReasoning) && (
        <Collapsible.Root>
          <Collapsible.Trigger className="ai-chat-agent-thinking__summary"
            aria-label={durationLabel === null ? undefined : `${durationLabel}，执行过程`}>
            {durationLabel ?? "执行过程"}
            <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
          </Collapsible.Trigger>
          <Collapsible.Content><ExecutionStages now={now} stages={visibleStages}
            streaming={false} animateText={false} compact={compact} /></Collapsible.Content>
        </Collapsible.Root>
      ) : (
        !beforeSteering && <ProcessingDuration duration={durationLabel} />
      )}
      {showInline && execution}
      {showDraft && liveLabel && <ReasoningText text={liveLabel} draft />}
      {trailingStatus}
      <AgentResult content={result} streaming={running} />
    </section>
    </AgentImageOwner.Provider>
  );
}
