import type {
  AgentToolCall,
  AiChatMessageStatus,
  AiChatTaskStatus,
} from "../../lib/ipc/bindings";

export type AgentToolPresentation =
  | { kind: "tool"; toolName: string }
  | { kind: "mcp"; integrationName: string; toolName: string };

export type AgentExecutionStage =
  | { kind: "tool"; call: AgentToolCall; presentation: AgentToolPresentation }
  | {
      kind: "current";
      state: "thinking" | "pausing" | "paused" | "cancelling" | "failed" | "cancelled";
    };

const knownToolNames: Readonly<Record<string, string>> = {
  current_datetime: "日期时间查询",
};

function readableIdentifier(value: string): string {
  const readable = value.replace(/[_-]+/g, " ").trim();
  return readable || value;
}

export function presentAgentTool(name: string): AgentToolPresentation {
  const doubleUnderscore = /^mcp__([^]+?)__(.+)$/i.exec(name);
  const colon = /^mcp:([^:]+):(.+)$/i.exec(name);
  const match = doubleUnderscore ?? colon;
  if (match?.[1] && match[2]) {
    return {
      kind: "mcp",
      integrationName: readableIdentifier(match[1].replace(/(?:_mcp|-mcp)$/i, "")),
      toolName: readableIdentifier(match[2]),
    };
  }
  return { kind: "tool", toolName: knownToolNames[name] ?? readableIdentifier(name) };
}

export function buildAgentExecutionStages(
  calls: AgentToolCall[],
  status: AiChatMessageStatus,
  taskStatus?: AiChatTaskStatus,
): AgentExecutionStage[] {
  const stages: AgentExecutionStage[] = calls.map((call) => ({
    kind: "tool",
    call,
    presentation: presentAgentTool(call.name),
  }));

  if (status === "failed") return [...stages, { kind: "current", state: "failed" }];
  if (status === "cancelled") return [...stages, { kind: "current", state: "cancelled" }];
  if (status !== "streaming" || calls.some((call) => call.status === "running")) return stages;

  const state = taskStatus === "paused" ? "paused"
    : taskStatus === "pausing" ? "pausing"
      : taskStatus === "cancelling" ? "cancelling"
        : "thinking";
  return [...stages, { kind: "current", state }];
}

export function agentToolStageLabel(
  call: AgentToolCall,
  presentation: AgentToolPresentation,
): string {
  if (presentation.kind === "mcp") {
    const target = `${presentation.integrationName} MCP 集成的 ${presentation.toolName}`;
    if (call.status === "running") return `正在使用 ${target}`;
    if (call.status === "completed") return `已使用 ${target}`;
    if (call.status === "failed") return `使用 ${target} 失败`;
    return `已中断使用 ${target}`;
  }
  if (call.status === "running") return `正在加载 ${presentation.toolName}`;
  if (call.status === "completed") return `加载了 ${presentation.toolName}`;
  if (call.status === "failed") return `加载 ${presentation.toolName} 失败`;
  return `已中断加载 ${presentation.toolName}`;
}

export function currentStageLabel(stage: Extract<AgentExecutionStage, { kind: "current" }>): string {
  return {
    thinking: "正在思考",
    pausing: "正在暂停，等待当前步骤结束…",
    paused: "Agent 已暂停",
    cancelling: "正在终止…",
    failed: "任务执行失败",
    cancelled: "任务已终止",
  }[stage.state];
}
