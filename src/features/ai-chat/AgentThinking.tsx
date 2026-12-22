import { AgentImageOwner, AgentImageStrip, toolPictures, type AgentPicture, type ImageOwner } from "./AgentImageStrip";
import { AgentActivityIcon, ImageScanningStatus } from "./AgentActivityIcon";
import {
  ChevronLeft,
  ChevronRight,
  RotateCw,
  CirclePause,
  CircleStop,
  CircleX,
  Wifi,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import Avatar from "boring-avatars";
import { useQuery } from "@tanstack/react-query";
import { Component, lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";

import type { AgentProcessDisplay } from "../../stores/agent-process-display";
import { agentFileIcon } from "./agent-file-icons";
import { planModeMarkdown } from "./composer-commands";
import { JsonCode, MessageAction, MessageResponse, Shimmer } from "../../components/ai-elements";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { commands, type AgentReplySurface, type AgentOutputRef, type AgentToolCall, type AiChatMessageStatus, type AiChatTaskStatus, type AiChatWebSearchStatus } from "../../lib/ipc/bindings";
import {
  formatToolPayload,
  buildAgentExecutionLayout,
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

import { planningLabel, type ReasoningSegment } from "./reasoning-stream";

export function isGptModel(modelId?: string) {
  return /gpt/i.test(modelId ?? "");
}

function ReasoningMarquee({ text }: { text: string }) {
  const singleLine = useMemo(() => text.replace(/\s+/gu, " ").trim(), [text]);
  const viewportRef = useRef<HTMLSpanElement>(null);
  const trackRef = useRef<HTMLSpanElement>(null);
  const [shift, setShift] = useState(0);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    const track = trackRef.current;
    if (!viewport || !track) return;

    const measure = () => {
      const containerWidth = viewport.clientWidth;
      const contentWidth = track.scrollWidth;
      const nextShift = containerWidth > 0 && contentWidth > containerWidth + 1
        ? contentWidth - containerWidth
        : 0;
      setShift(current => (current === nextShift ? current : nextShift));
    };

    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(viewport);
    observer.observe(track);
    return () => observer.disconnect();
  }, [singleLine]);

  const trackStyle = shift > 0
    ? ({ "--ai-chat-reasoning-marquee-shift": `-${shift}px` } as CSSProperties)
    : undefined;

  return (
    <span className="ai-chat-reasoning-marquee" ref={viewportRef} data-overflow={shift > 0 ? "true" : undefined}>
      <span className="ai-chat-reasoning-marquee__track" ref={trackRef} style={trackStyle}>
        {singleLine}
      </span>
    </span>
  );
}

export function ReasoningText({ text, draft, active = true }: { text: string; draft: boolean; active?: boolean }) {
  if (!text.trim()) return null;
  if (draft) return (
    <span className="ai-chat-agent-current-stage" data-status="thinking" role="status">
      <Shimmer as="span" className="ai-chat-thinking">{planningLabel(text) || "正在思考"}</Shimmer>
    </span>
  );
  return (
    <Collapsible.Root className="ai-chat-reasoning">
      <Collapsible.Trigger
        className="ai-chat-agent-current-stage ai-chat-agent-tool__trigger ai-chat-reasoning__trigger"
        data-status="thinking"
        data-marquee={active ? "true" : undefined}
        aria-label={active ? "正在思考，点击展开思考过程" : undefined}
      >
        {active ? <ReasoningMarquee text={text} /> : "思考过程"}
        <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
      </Collapsible.Trigger>
      <Collapsible.Content className="ai-chat-agent-tool__payload"><pre>{text}</pre></Collapsible.Content>
    </Collapsible.Root>
  );
}

type AgentExecutionProps = {
  reasoning?: string | undefined;
  reasoningSegments?: readonly ReasoningSegment[] | undefined;
  draft?: string | undefined;
  imageOwner?: ImageOwner;
  segment?: "beforeSteering" | "afterSteering" | undefined;
  display?: AgentProcessDisplay;
  terminalStatusInToolbar?: boolean;
  reconnectAttempt?: number | undefined;
  scanningImage?: boolean;
  webSearchStatus?: AiChatWebSearchStatus | undefined;
  calls: AgentToolCall[];
  replySurfaces?: readonly AgentReplySurface[] | undefined;
  onUiAction?: ((text: string) => void) | undefined;
  content: string;
  status: AiChatMessageStatus;
  taskStatus?: AiChatTaskStatus | undefined;
  startedAt?: number | undefined;
  createdAt?: string | undefined;
  updatedAt?: string | undefined;
};

const ChartSurface = lazy(() => import("./AgentChartSurface"));
const BasicSurface = lazy(() => import("./AgentBasicSurface"));

class ReplySurfaceBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  override render() {
    return this.state.failed ? <p role="status">回复组件无法显示</p> : this.props.children;
  }
}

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
  const [page, setPage] = useState(0);
  const result = useQuery({
    queryKey: ["ai-tool-output", reference, page],
    queryFn: () => commandData(commands.readAiToolOutputPage(reference, page)),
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
        <p role="alert">{errorMessage(result.error)}</p>
        <MessageAction tooltip="重新读取" onClick={() => void result.refetch()}><RotateCw aria-hidden="true" size={14} /></MessageAction>
      </> : reference.isJson && result.data !== undefined ? <JsonCode>{result.data}</JsonCode> : <pre aria-busy={result.isPending}>{result.data ?? "正在读取…"}</pre>}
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

const subagentColorTokens = Array.from({ length: 5 }, (_, index) => `--ai-chat-subagent-avatar-color-${index + 1}`);
const subagentColors = subagentColorTokens.map(token => `var(${token})`);

function subagentAvatarStyle(id: string): CSSProperties | undefined {
  // The runtime derives this stable ID from the random task UUID. Each color uses six different hex digits.
  const seed = /^subagent:([\da-f]{64})$/i.exec(id)?.[1];
  if (!seed) return undefined;
  return Object.fromEntries(subagentColorTokens.map((token, index) => [
    token, "#" + seed.slice(index * 6, (index + 1) * 6),
  ])) as CSSProperties;
}
export function SubagentAvatar({ id, size = "var(--ai-chat-activity-icon-size)", className = "ai-chat-agent-tool__avatar" }: {
  id: string;
  size?: number | string;
  className?: string;
}) {
  return (
    <Avatar
      name={id}
      variant="marble"
      colors={subagentColors}
      style={subagentAvatarStyle(id)}
      aria-hidden="true"
      size={size}
      className={className}
    />
  );
}

const subagentStatuses = {
  running: "执行中", completed: "已完成", failed: "失败", interrupted: "已中断",
};

function ToolTrigger({ icon, label, running, pulse, command, file, isGroupItem, subagent, compact }: {
  icon: AgentActivityIconName; label: string; running: boolean; pulse: string | undefined;
  command: string | undefined; file: ToolStageModel["file"]; isGroupItem: boolean;
  compact?: boolean;
  subagent?: { id: string; status: AgentToolCall["status"] } | undefined;
}) {
  const fileIcon = file && agentFileIcon(file.name);
  const text = file?.name ?? label;
  const showLabel = !command || !isGroupItem;
  const commandLine = command?.trim().replace(/[\r\n\u2028\u2029]+/g, " ");
  return (
    <Collapsible.Trigger
      className="ai-chat-agent-tool__trigger"
      data-compact={compact || undefined}
      data-command={command ? (isGroupItem ? "row" : "summary") : undefined}
      title={subagent ? label : file?.path ?? command}
      data-subagent={subagent ? "" : undefined}
      aria-label={compact ? undefined : commandLine ? `${label} ${commandLine}` : file ? label : undefined}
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
        {subagentStatuses[subagent.status]}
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
  let label = delegation ? `${delegation.role} · ${delegation.objective}` : groupItemLabel ?? active?.runningLabel ?? latest.label;
  if (stage.kind === "operations") {
    label = summarizeOperations(stage.tools, live);
    if (tools.some(tool => tool.call.status === "interrupted")) label += " · 有中断记录";
  }
  return (
    <Collapsible.Root className="ai-chat-agent-tool"
      {...(displayed.icon === "image-scanning" && displayed.call.name !== "analyze_image" ? { defaultOpen: true } : {})}>
      <ToolTrigger icon={displayed.icon} label={label} running={!!active} pulse={toolPulse(displayed, live)}
        command={displayed.command} file={isGroupItem ? displayed.file : undefined} isGroupItem={isGroupItem}
        subagent={delegation ? { id: displayed.call.id, status: displayed.call.status } : undefined} />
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
  const label = tool.delegation ? `${tool.delegation.role} · ${tool.delegation.objective}`
    : running ? tool.runningLabel : tool.label;
  return (
    <Collapsible.Root className="ai-chat-agent-tool">
      <ToolTrigger compact icon={tool.icon} label={label} running={running}
        pulse={toolPulse(tool, live)} command={tool.command} file={undefined} isGroupItem={false}
        subagent={tool.delegation ? { id: tool.call.id, status: tool.call.status } : undefined} />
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
  const StatusIcon = stage.state === "paused" ? CirclePause
    : stage.state === "cancelled" ? CircleStop : CircleX;
  return (
    <span className="ai-chat-agent-current-stage" data-status={stage.state} role="status">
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

function ExecutionStages({ stages, streaming, animateText, activeReasoningId, now, compact, onUiAction }: {
  stages: AgentExecutionStage[];
  streaming: boolean;
  animateText: boolean;
  activeReasoningId?: string | undefined;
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
    } else if (stage.kind === "reasoning") {
      finishRun();
      rows.push(
        <ReasoningText
          key={`reasoning-${stage.id}`}
          text={stage.content}
          draft={false}
          active={streaming && activeReasoningId === stage.id}
        />,
      );
    } else if (stage.kind === "surface") {
      finishRun();
      const { surface } = stage.item;
      const chart = surface.createSurface.catalogId === "urn:tools-desktop:a2ui:charts:v1";
      rows.push(<ReplySurfaceBoundary key={surface.createSurface.surfaceId}>
        <Suspense fallback={null}>
          {chart ? <ChartSurface message={surface} /> : <BasicSurface message={surface} onUiAction={onUiAction} />}
        </Suspense>
      </ReplySurfaceBoundary>);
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

export function AgentExecution({
  draft,
  reasoning,
  reasoningSegments,
  imageOwner,
  segment,
  display = "detailed",
  reconnectAttempt,
  scanningImage = false,
  webSearchStatus,
  calls,
  replySurfaces,
  onUiAction,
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
    () => buildAgentExecutionLayout(calls, content, status, taskStatus, replySurfaces, effectiveReasoningSegments),
    [calls, content, status, taskStatus, replySurfaces, effectiveReasoningSegments],
  );

  const reconnecting = running && !!reconnectAttempt && (!taskStatus || taskStatus === "running");
  const searchingWeb = webSearchStatus === "searching";
  const initialImage = scanningImage && !searchingWeb && !reconnecting && running
    && (!taskStatus || taskStatus === "running") && !content.trim()
    && calls.every(call => call.name === "read_memory" && call.status === "completed");
  const progressing = running && (!taskStatus || taskStatus === "running");
  const showDraft = progressing && !beforeSteering && !!draft?.trim();
  const hasReasoning = effectiveReasoningSegments.length > 0;
  const thinking = progressing && !reconnecting && !searchingWeb && stages.some(stage =>
    stage.kind === "current" && (stage.state === "starting" || stage.state === "thinking"));
  const activeReasoningId = thinking ? effectiveReasoningSegments.at(-1)?.id : undefined;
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
  const hasReplySurfaces = !!replySurfaces?.length;
  const isReplyPart = (stage: AgentExecutionStage) => stage.kind === "surface" || stage.kind === "text";
  const foldedStages = hasReplySurfaces ? visibleStages.filter(stage => !isReplyPart(stage)) : visibleStages;
  const execution = <ExecutionStages now={now}
    stages={completed ? visibleStages.filter(isReplyPart) : visibleStages}
    streaming={progressing} animateText={progressing && !beforeSteering}
    activeReasoningId={activeReasoningId} compact={compact} onUiAction={onUiAction} />;
  return (
    <AgentImageOwner.Provider value={imageOwner}>
    <section aria-label="任务执行" className="ai-chat-agent-thinking">
      {completed ? (foldedStages.length > 0 || hasReasoning) && (
        <Collapsible.Root>
          <Collapsible.Trigger className="ai-chat-agent-thinking__summary"
            aria-label={durationLabel === null ? undefined : `${durationLabel}，执行过程`}>
            {durationLabel ?? "执行过程"}
            <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
          </Collapsible.Trigger>
          <Collapsible.Content><ExecutionStages now={now} stages={foldedStages}
            streaming={false} animateText={false} compact={compact} /></Collapsible.Content>
        </Collapsible.Root>
      ) : (
        !beforeSteering && <ProcessingDuration duration={durationLabel} />
      )}
      {(!completed || hasReplySurfaces) && execution}
      {showDraft && draft && <ReasoningText text={draft} draft />}
      {trailingStatus}
      <AgentResult content={result} streaming={running} />
    </section>
    </AgentImageOwner.Provider>
  );
}
