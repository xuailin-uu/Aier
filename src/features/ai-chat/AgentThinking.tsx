import {
  Blocks,
  ChevronRight,
  CircleCheck,
  CirclePause,
  CircleStop,
  CircleX,
  LoaderCircle,
  Wrench,
} from "lucide-react";
import { Collapsible } from "radix-ui";
import { useEffect, useState } from "react";

import { Shimmer } from "../../components/ai-elements";
import type { AgentToolCall, AiChatMessageStatus, AiChatTaskStatus } from "../../lib/ipc/bindings";
import {
  agentToolStageLabel,
  buildAgentExecutionStages,
  currentStageLabel,
  type AgentExecutionStage,
} from "./agent-execution-model";
import { formatElapsedDuration, formatProcessedDuration } from "./message-time";

type AgentExecutionProps = {
  calls: AgentToolCall[];
  status: AiChatMessageStatus;
  taskStatus?: AiChatTaskStatus | undefined;
  startedAt?: number | undefined;
  updatedAt?: string | undefined;
};

function useProcessingDuration({ startedAt, updatedAt, running }: {
  startedAt: number | undefined;
  updatedAt: string | undefined;
  running: boolean;
}): string | null {
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    if (!running || startedAt === undefined) return;
    // Only this label refreshes; streaming Markdown and the tool chain do not rerender.
    const timer = window.setInterval(() => setNow(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [running, startedAt]);

  if (startedAt === undefined) return null;
  const parsedEnd = updatedAt ? Date.parse(updatedAt) : Number.NaN;
  const end = !running && Number.isFinite(parsedEnd) ? parsedEnd : now;
  return formatElapsedDuration(startedAt, end);
}

function ProcessingDuration({ duration }: { duration: string | null }) {
  if (duration === null) return null;
  return (
    <p className="ai-chat-agent-thinking__duration" role="timer" aria-live="off">
      {formatProcessedDuration(duration)}
    </p>
  );
}

function StageStatusIcon({ status }: { status: AgentToolCall["status"] }) {
  if (status === "running") {
    return <LoaderCircle aria-label="进行中" className="ai-chat-agent-stage__status is-spinning" size={14} />;
  }
  if (status === "completed") {
    return <CircleCheck aria-label="成功" className="ai-chat-agent-stage__status" size={14} />;
  }
  if (status === "failed") {
    return <CircleX aria-label="失败" className="ai-chat-agent-stage__status" size={14} />;
  }
  return <CircleStop aria-label="已中断" className="ai-chat-agent-stage__status" size={14} />;
}

function ToolStage({ stage }: { stage: Extract<AgentExecutionStage, { kind: "tool" }> }) {
  const { call, presentation } = stage;
  const ToolIcon = presentation.kind === "mcp" ? Blocks : Wrench;
  return (
    <Collapsible.Root className="ai-chat-agent-tool" data-status={call.status}>
      <Collapsible.Trigger className="ai-chat-agent-tool__trigger">
        <ToolIcon aria-hidden="true" className="ai-chat-agent-stage__kind" size={14} />
        <span className="ai-chat-agent-stage__label">
          {agentToolStageLabel(call, presentation)}
        </span>
        <StageStatusIcon status={call.status} />
        <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
      </Collapsible.Trigger>
      <Collapsible.Content className="ai-chat-agent-tool__content">
        <p>参数</p><pre>{call.arguments}</pre>
        {call.output !== null && <><p>结果</p><pre>{call.output}</pre></>}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function CurrentStage({ stage }: {
  stage: Extract<AgentExecutionStage, { kind: "current" }>;
}) {
  const label = currentStageLabel(stage);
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

function ExecutionStages({ stages }: { stages: AgentExecutionStage[] }) {
  return (
    <div className="ai-chat-agent-thinking__content">
      {stages.map((stage, index) => stage.kind === "tool" ? (
        <ToolStage key={stage.call.id} stage={stage} />
      ) : (
        <CurrentStage key={`${stage.state}-${index}`} stage={stage} />
      ))}
    </div>
  );
}

export function AgentExecution({
  calls,
  status,
  taskStatus,
  startedAt,
  updatedAt,
}: AgentExecutionProps) {
  const running = status === "streaming";
  const duration = useProcessingDuration({ startedAt, updatedAt, running });
  const stages = buildAgentExecutionStages(calls, status, taskStatus);

  if (status === "completed") {
    return (
      <Collapsible.Root className="ai-chat-agent-thinking ai-chat-agent-thinking--completed">
        <Collapsible.Trigger className="ai-chat-agent-thinking__summary">
          <span>{duration === null ? "已处理" : formatProcessedDuration(duration)}</span>
          <ChevronRight aria-hidden="true" className="ai-chat-agent-stage__chevron" size={14} />
        </Collapsible.Trigger>
        <Collapsible.Content>
          <ExecutionStages stages={stages} />
        </Collapsible.Content>
      </Collapsible.Root>
    );
  }

  return (
    <section aria-label="任务执行" className="ai-chat-agent-thinking">
      <ProcessingDuration duration={duration} />
      <ExecutionStages stages={stages} />
    </section>
  );
}
