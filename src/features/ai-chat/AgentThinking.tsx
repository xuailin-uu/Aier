import { AgentActivityIcon, ImageScanningStatus } from "./AgentActivityIcon";
import {
  ChevronLeft,
  ChevronRight,
  RotateCw,
  Download,
  CirclePause,
  CircleStop,
  CircleX,
  Wifi,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import Avatar from "boring-avatars";
import { useQuery } from "@tanstack/react-query";
import { Component, lazy, memo, Suspense, useEffect, useMemo, useState, type CSSProperties, type ReactNode } from "react";

import type { AgentProcessDisplay } from "../../stores/agent-process-display";
import { aiTextGenerationFailurePresentation } from "./generation-failure-toast";
import { agentFileIcon } from "./agent-file-icons";
import { planModeMarkdown } from "./composer-commands";
import { Attachment, AttachmentInfo, Attachments, JsonCode, MessageAction, MessageResponse, Shimmer } from "../../components/ai-elements";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { commands, type AgentReplySurface, type AgentOutputRef, type AgentToolCall, type AiChatMessageStatus, type AiChatTaskStatus, type AiChatWebSearchStatus } from "../../lib/ipc/bindings";
import {
  formatToolPayload,
  buildAgentExecutionLayout,
  currentStageLabel,
  latestAgentFileChange,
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

type AgentExecutionProps = {
  segment?: "beforeSteering" | "afterSteering" | undefined;
  display?: AgentProcessDisplay;
  reconnectAttempt?: number | undefined;
  failureCode?: string | null | undefined;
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

function ToolPayload({ label, value, meta, children }: {
  label: string; value: string; meta?: ReactNode; children?: ReactNode;
}) {
  const payload = useMemo(() => formatToolPayload(value), [value]);
  return (
    <section aria-label={label} className="ai-chat-agent-tool__payload">
      <div className="ai-chat-agent-tool__payload-header">
        <span>{label}</span>{meta}
      </div>
      {payload.language === "json" ? <JsonCode>{payload.content}</JsonCode> : <pre>{payload.content}</pre>}
      {children}
    </section>
  );
}

export const AgentFileChanges = memo(function AgentFileChanges({ calls }: { calls: AgentToolCall[] }) {
  const changes = latestAgentFileChange(calls)?.summary;
  if (!changes) return null;
  return (
    <output className="ai-chat-composer__changes" aria-label="本轮文件差异"
      title={changes.uncounted ? changes.uncounted + " 个二进制或未加载的文件仅计入文件数" : undefined}>
      <span>{changes.files} 个文件已变更</span>
      <span data-change="added" aria-label={"新增 " + changes.added + " 行"}>+{changes.added}</span>
      <span data-change="removed" aria-label={"删除 " + changes.removed + " 行"}>-{changes.removed}</span>
    </output>
  );
});

function PagedToolOutput({ reference, meta, children }: {
  reference: AgentOutputRef; meta: ReactNode; children?: ReactNode;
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
      {children}
    </section>
  );
}

function ShellArtifacts({ call }: { call: AgentToolCall }) {
  if (!["execute", "run_script", "write_file", "edit_file", "mcp__task_bash"].includes(call.name) || call.status !== "completed" || !call.output) return null;
  try {
    const result: unknown = JSON.parse(call.output);
    if (!result || typeof result !== "object" || !("artifacts" in result) || !Array.isArray(result.artifacts)
      || !("exitCode" in result) || result.exitCode !== 0 || !("error" in result) || result.error !== null) return null;
    const links = result.artifacts.slice(0, 16).flatMap((file: unknown) => {
      if (!file || typeof file !== "object" || !("path" in file) || typeof file.path !== "string"
        || !("text" in file) || typeof file.text !== "string" || file.text.length > 32768
        || !("role" in file) || !["script", "deliverable"].includes(String(file.role))) return [];
      const filename = file.path.split("/").at(-1);
      if (!filename) return [];
      const url = "data:application/octet-stream;charset=utf-8," + encodeURIComponent(file.text);
      const label = `下载${file.role === "script" ? "脚本" : "交付文件"} ${file.path}`;
      return [<Attachment key={file.path} data={{ type: "file", id: file.path, filename: file.path, mediaType: "text/plain", url }}>
        <AttachmentInfo />
        <a aria-label={label} className="ai-element-message__action" download={filename} href={url} title={label}>
          <Download aria-hidden="true" size={14} />
        </a>
      </Attachment>];
    });
    return links.length > 0 ? <Attachments variant="list">{links}</Attachments> : null;
  } catch {
    return null;
  }
}

function ToolDetails({ tool, now }: { tool: ToolStageModel; now: number }) {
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
  const artifacts = <ShellArtifacts call={call} />;
  return (
    <>
      <ToolPayload label="参数" value={args} meta={!hasResult && meta} />
      {call.outputRef
        ? <PagedToolOutput key={JSON.stringify(call.outputRef)} reference={call.outputRef} meta={meta}>{artifacts}</PagedToolOutput>
        : output !== null && <ToolPayload label="结果" value={output} meta={meta}>{artifacts}</ToolPayload>}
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
        ? <Avatar name={subagent.id} variant="marble" colors={subagentColors} style={subagentAvatarStyle(subagent.id)} aria-hidden="true"
            size="var(--ai-chat-activity-icon-size)" className="ai-chat-agent-tool__avatar" />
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

function ToolStage({ stage, now, live, isGroupItem = false, groupItemLabel, compact }: {
  stage: ToolStageModel | OperationGroup; now: number; live: boolean; isGroupItem?: boolean; groupItemLabel?: string | undefined;
  compact?: boolean;
}) {
  const tools = stage.kind === "operations" ? stage.tools : [stage];
  const active = live ? tools.find(tool => tool.call.status === "running") : undefined;
  const latest = stage.kind === "tool" ? stage : stage.tools.at(-1) ?? stage.tools[0];
  const recent = live && latest.call.startedAtMs !== null && latest.call.durationMs !== null
    && Date.now() - latest.call.startedAtMs - latest.call.durationMs < 1000;
  const pulse = active?.call.id ?? (recent ? latest.call.id : undefined);
  const displayed = active ?? latest;
  const delegation = displayed.delegation;
  let label = delegation ? `${delegation.role} · ${delegation.objective}` : groupItemLabel ?? active?.runningLabel ?? latest.label;
  if (stage.kind === "operations") {
    label = summarizeOperations(stage.tools, live);
    if (tools.some(tool => tool.call.status === "interrupted")) label += " · 有中断记录";
  }
  return (
    <Collapsible.Root className="ai-chat-agent-tool">
      <ToolTrigger icon={displayed.icon} label={label} running={!!active} pulse={pulse}
        command={displayed.command} file={isGroupItem ? displayed.file : undefined} isGroupItem={isGroupItem}
        compact={compact === true}
        subagent={delegation ? { id: displayed.call.id, status: displayed.call.status } : undefined} />
      <Collapsible.Content className={stage.kind === "operations" ? "ai-chat-agent-tool__children" : "ai-chat-agent-tool__content"}>
        {stage.kind === "operations"
          ? stage.tools.map(tool => <ToolStage key={tool.call.id} stage={tool} live={live} now={now} isGroupItem groupItemLabel={tool.mcpNames?.tool} />)
          : <>
              {!!delegation?.tools.length && <div className="ai-chat-agent-tool__children">
                {delegation.tools.map(tool => <ToolStage key={tool.call.id} stage={tool} live={live} now={now} isGroupItem />)}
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
  if (tools.length === 1 && latest.command) {
    return <ToolStage stage={latest} live={live} now={now} compact />;
  }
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
        pulse={running ? tool.call.id : undefined} command={tool.command} file={undefined} isGroupItem={false}
        subagent={tool.delegation ? { id: tool.call.id, status: tool.call.status } : undefined} />
      <Collapsible.Content className="ai-chat-agent-tool__children">
        {tools.map(item => <ToolStage key={item.call.id} stage={item} live={live} now={now} />)}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function CurrentStage({ stage, failureCode }: {
  failureCode?: string | null | undefined;
  stage: Extract<AgentExecutionStage, { kind: "current" }>;
}) {
  const label = stage.state === "failed" && failureCode
    ? aiTextGenerationFailurePresentation({ code: failureCode, message: "", retryable: false }).title : currentStageLabel(stage);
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

function ExecutionStages({ stages, streaming, animateText, now, failureCode, compact, onUiAction }: {
  failureCode?: string | null | undefined;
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
      const { surface } = stage.item;
      const chart = surface.createSurface.catalogId === "urn:tools-desktop:a2ui:charts:v1";
      rows.push(<ReplySurfaceBoundary key={surface.createSurface.surfaceId}>
        <Suspense fallback={null}>
          {chart ? <ChartSurface message={surface} /> : <BasicSurface message={surface} onUiAction={onUiAction} />}
        </Suspense>
      </ReplySurfaceBoundary>);
    } else if (stage.kind === "current") {
      finishRun();
      rows.push(<CurrentStage key="current" failureCode={failureCode} stage={stage} />);
    } else if (stage.kind === "tool" && stage.call.name === "skills") {
      finishRun();
      rows.push(<ToolStage key={stage.call.id} now={now} stage={stage} live={streaming} compact={compact} />);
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
  segment,
  display = "detailed",
  reconnectAttempt,
  scanningImage = false,
  webSearchStatus,
  calls,
  replySurfaces,
  onUiAction,
  failureCode,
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
  const { stages, result } = useMemo(() => buildAgentExecutionLayout(calls, content, status, taskStatus, replySurfaces),
    [calls, content, status, taskStatus, replySurfaces]);

  const reconnecting = running && !!reconnectAttempt && (!taskStatus || taskStatus === "running");
  const searchingWeb = webSearchStatus === "searching";
  const initialImage = scanningImage && !searchingWeb && !reconnecting && running
    && (!taskStatus || taskStatus === "running") && !content.trim()
    && calls.every(call => call.name === "read_memory" && call.status === "completed");
  const visibleStages = stages.flatMap((stage): AgentExecutionStage[] => {
    if (stage.kind !== "current") return [stage];
    if (beforeSteering || reconnecting) return [];
    if ((searchingWeb || initialImage) && (stage.state === "starting" || stage.state === "thinking")) return [];
    if (stage.state === "starting" && (webSearchStatus || segment === "afterSteering")) return [{ kind: "current", state: "thinking" }];
    return [stage];
  });
  const progressing = running && (!taskStatus || taskStatus === "running");
  const compact = display === "compact";
  const trailingStatus = initialImage ? <ImageScanningStatus key="image" /> : reconnecting ? (
    <span key="reconnect" className="ai-chat-agent-current-stage" role="status">
      <Wifi aria-hidden="true" size={14} />
      <span>正在重连（{reconnectAttempt}/5）</span>
    </span>
  ) : null;
  const completed = status === "completed";
  const hasReplySurfaces = !!replySurfaces?.length;
  const isReplyPart = (stage: AgentExecutionStage) => stage.kind === "surface" || stage.kind === "text";
  const foldedStages = hasReplySurfaces ? visibleStages.filter(stage => !isReplyPart(stage)) : visibleStages;
  const execution = <ExecutionStages failureCode={failureCode} now={now}
    stages={completed ? visibleStages.filter(isReplyPart) : visibleStages}
    streaming={progressing} animateText={progressing && !beforeSteering} compact={compact} onUiAction={onUiAction} />;
  return (
    <section aria-label="任务执行" className="ai-chat-agent-thinking">
      {completed ? foldedStages.length > 0 && (
        <Collapsible.Root>
          <Collapsible.Trigger className="ai-chat-agent-thinking__summary"
            aria-label={durationLabel === null ? undefined : `${durationLabel}，执行过程`}>
            {durationLabel ?? "执行过程"}
            <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
          </Collapsible.Trigger>
          <Collapsible.Content><ExecutionStages failureCode={failureCode} now={now} stages={foldedStages}
            streaming={false} animateText={false} compact={compact} /></Collapsible.Content>
        </Collapsible.Root>
      ) : (
        !beforeSteering && <ProcessingDuration duration={durationLabel} />
      )}
      {(!completed || hasReplySurfaces) && execution}
      {trailingStatus}
      <AgentResult content={result} streaming={running} />
    </section>
  );
}
