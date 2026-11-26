import {
  Blocks,
  ChevronLeft,
  ChevronRight,
  RotateCw,
  CodeXml,
  Download,
  CirclePause,
  CircleStop,
  CircleX,
  Wrench,
  Wifi,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { aiTextGenerationFailurePresentation } from "./generation-failure-toast";
import { Attachment, AttachmentInfo, Attachments, MessageAction, MessageResponse, Shimmer } from "../../components/ai-elements";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { commands, type AgentOutputRef, type AgentToolCall, type AiChatMessageStatus, type AiChatTaskStatus } from "../../lib/ipc/bindings";
import {
  formatToolPayload,
  groupAgentExecutionStages,
  type AgentCallGroup,
  type AgentToolGroup,
  buildAgentExecutionLayout,
  currentStageLabel,
  type AgentExecutionStage,
} from "./agent-execution-model";
import {
  formatProcessedDuration,
  formatProcessingDuration,
  formatToolDuration,
  resolveToolDurationMs,
} from "./message-time";

type AgentExecutionProps = {
  reconnectAttempt?: number | undefined;
  failureCode?: string | null | undefined;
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
      {formatProcessedDuration(duration)}
    </p>
  );
}

function ToolPayload({ label, value }: { label: string; value: string }) {
  const payload = formatToolPayload(value);
  return (
    <section aria-label={label} className="ai-chat-agent-tool__payload">
      <div className="ai-chat-agent-tool__payload-header">
        <CodeXml aria-hidden="true" size={16} />
        <span>{payload.language}</span><span>{label}</span>
      </div>
      <pre>{payload.content}</pre>
    </section>
  );
}

function PagedToolOutput({ reference }: { reference: AgentOutputRef }) {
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
      </div>
      {result.isError ? <>
        <p role="alert">{errorMessage(result.error)}</p>
        <MessageAction tooltip="重新读取" onClick={() => void result.refetch()}><RotateCw aria-hidden="true" size={14} /></MessageAction>
      </> : <pre aria-busy={result.isPending}>{result.data ?? "正在读取…"}</pre>}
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

function ToolStage({ stage, now }: {
  stage: Extract<AgentExecutionStage, { kind: "tool" }>;
  now: number;
}) {
  const { call, presentation } = stage;
  const ToolIcon = presentation.kind === "mcp" ? Blocks : Wrench;
  const durationMs = resolveToolDurationMs({
    startedAtMs: call.startedAtMs,
    durationMs: call.durationMs,
    running: call.status === "running",
    now,
  });
  const statusLabel = {
    running: "执行中", completed: "执行成功", failed: "执行失败", interrupted: "已中断",
  }[call.status];
  return (
    <Collapsible.Root className="ai-chat-agent-tool">
      <Collapsible.Trigger className="ai-chat-agent-tool__trigger">
        <ToolIcon aria-hidden="true" className="ai-chat-agent-stage__kind" size={14} />
        {call.status === "running" ? (
          <Shimmer as="span" className="ai-chat-agent-stage__label">{presentation.toolName}</Shimmer>
        ) : (
          <span className="ai-chat-agent-stage__label">{presentation.toolName}</span>
        )}
        <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
      </Collapsible.Trigger>
      <Collapsible.Content className="ai-chat-agent-tool__content">
        <div className="ai-chat-agent-tool__metadata">
          <span>{statusLabel}</span>
          <span>耗时 {durationMs === null ? "未记录" : formatToolDuration(durationMs)}</span>
        </div>
        <ShellArtifacts call={call} />
        <ToolPayload label="参数" value={call.arguments} />
        {call.outputRef
          ? <PagedToolOutput key={JSON.stringify(call.outputRef)} reference={call.outputRef} />
          : call.output !== null && <ToolPayload label="结果" value={call.output} />}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function ToolGroup({ group, now }: { group: AgentToolGroup; now: number }) {
  const first = group.stages[0];
  if (!first) return null;
  if (group.stages.length === 1) return <ToolStage now={now} stage={first} />;
  const ToolIcon = first.presentation.kind === "mcp" ? Blocks : Wrench;
  const running = group.stages.some((stage) => stage.call.status === "running");
  const label = `${first.presentation.toolName} · ${group.stages.length} 次调用`;
  return (
    <Collapsible.Root className="ai-chat-agent-tool">
      <Collapsible.Trigger className="ai-chat-agent-tool__trigger">
        <ToolIcon aria-hidden="true" className="ai-chat-agent-stage__kind" size={14} />
        {running ? (
          <Shimmer as="span" className="ai-chat-agent-stage__label">{label}</Shimmer>
        ) : (
          <span className="ai-chat-agent-stage__label">{label}</span>
        )}
        <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
      </Collapsible.Trigger>
      <Collapsible.Content className="ai-chat-agent-tool__children">
        {group.stages.map((stage) => (
          <ToolStage key={stage.call.id} now={now} stage={stage} />
        ))}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function CallGroup({ group, now }: { group: AgentCallGroup; now: number }) {
  const children = group.tools.map((tool) => <ToolGroup group={tool} key={tool.key} now={now} />);
  if (group.integrationName === null) return <>{children}</>;
  const running = group.tools.some((tool) => tool.stages.some((stage) => stage.call.status === "running"));
  const label = `${running ? "正在使用" : "已使用"} ${group.integrationName} MCP`;
  return (
    <Collapsible.Root className="ai-chat-agent-tool">
      <Collapsible.Trigger className="ai-chat-agent-tool__trigger">
        <Blocks aria-hidden="true" className="ai-chat-agent-stage__kind" size={14} />
        {running ? (
          <Shimmer as="span" className="ai-chat-agent-stage__label">{label}</Shimmer>
        ) : (
          <span className="ai-chat-agent-stage__label">{label}</span>
        )}
        <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
      </Collapsible.Trigger>
      <Collapsible.Content className="ai-chat-agent-tool__children">{children}</Collapsible.Content>
    </Collapsible.Root>
  );
}

function CurrentStage({ stage, failureCode }: {
  failureCode?: string | null | undefined;
  stage: Extract<AgentExecutionStage, { kind: "current" }>;
}) {
  const label = stage.state === "failed" && failureCode
    ? aiTextGenerationFailurePresentation({ code: failureCode, message: "", retryable: false }).title : currentStageLabel(stage);
  const pending = stage.state === "thinking" || stage.state === "pausing" || stage.state === "cancelling";
  const StatusIcon = stage.state === "paused" ? CirclePause
    : stage.state === "cancelled" ? CircleStop : CircleX;
  return (
    <div className="ai-chat-agent-current-stage" data-status={stage.state} role="status">
      {pending ? (
        <Shimmer as="span" className="ai-chat-thinking">{label}</Shimmer>
      ) : (
        <>
          <StatusIcon aria-hidden="true" className="ai-chat-agent-stage__status" size={14} />
          <span>{label}</span>
        </>
      )}
      <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
    </div>
  );
}

function ExecutionStages({ stages, streaming, now, failureCode }: {
  failureCode?: string | null | undefined;
  stages: AgentExecutionStage[];
  streaming: boolean;
  now: number;
}) {
  return (
    <div className="ai-chat-agent-thinking__content">
      {groupAgentExecutionStages(stages).map((stage, index) => {
        if (stage.kind === "calls") {
          return <CallGroup group={stage} key={stage.key} now={now} />;
        }
        if (stage.kind === "text") {
          return (
            <div className="ai-chat-agent-thinking__text" key={`text-${index}`}>
              <MessageResponse isAnimating={streaming}>{stage.content}</MessageResponse>
            </div>
          );
        }
        return <CurrentStage failureCode={failureCode} key={`${stage.state}-${index}`} stage={stage} />;
      })}
    </div>
  );
}

function AgentResult({ content, streaming }: { content: string; streaming: boolean }) {
  if (!content.trim()) return null;
  return (
    <section aria-label="最终结果" className="ai-chat-agent-result">
      <MessageResponse isAnimating={streaming}>{content}</MessageResponse>
    </section>
  );
}

export function AgentExecution({
  reconnectAttempt,
  calls,
  failureCode,
  content,
  status,
  taskStatus,
  startedAt,
  createdAt,
  updatedAt,
}: AgentExecutionProps) {
  const running = status === "streaming";
  const now = useProcessingNow(running);
  const duration = formatProcessingDuration({
    liveStartedAt: startedAt,
    createdAt,
    updatedAt,
    running,
    now,
  });
  const { stages, result } = buildAgentExecutionLayout(calls, content, status, taskStatus);

  const reconnecting = running && !!reconnectAttempt && (!taskStatus || taskStatus === "running");
  return (
    <section aria-label="任务执行" className="ai-chat-agent-thinking">
      <ProcessingDuration duration={duration} />
      <ExecutionStages failureCode={failureCode} now={now} stages={reconnecting
        ? stages.filter(stage => stage.kind !== "current") : stages} streaming={running} />
      {reconnecting && (
        <div className="ai-chat-agent-current-stage" role="status">
          <Wifi aria-hidden="true" size={14} />
          <span>正在重连（{reconnectAttempt}/5）</span>
        </div>
      )}
      <AgentResult content={result} streaming={running} />
    </section>
  );
}
