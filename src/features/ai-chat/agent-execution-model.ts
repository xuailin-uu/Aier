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
  | { kind: "text"; content: string }
  | {
      kind: "current";
      state: "thinking" | "pausing" | "paused" | "cancelling" | "failed" | "cancelled";
    };

export type AgentExecutionLayout = {
  stages: AgentExecutionStage[];
  result: string;
};

type ToolStage = Extract<AgentExecutionStage, { kind: "tool" }>;
export type AgentToolGroup = { key: string; stages: ToolStage[] };
export type AgentCallGroup = {
  kind: "calls";
  key: string;
  integrationName: string | null;
  tools: AgentToolGroup[];
  count: number;
};
export type AgentExecutionRow = Exclude<AgentExecutionStage, ToolStage> | AgentCallGroup;

// Text separates execution phases; never move a call across an explanation.
// Use raw identifiers for identity so similarly displayed MCP names stay distinct.
export function groupAgentExecutionStages(stages: AgentExecutionStage[]): AgentExecutionRow[] {
  const rows: AgentExecutionRow[] = [];
  const groups = new Map<string, AgentCallGroup>();
  const toolGroups = new Map<string, AgentToolGroup>();
  for (const stage of stages) {
    if (stage.kind !== "tool") {
      rows.push(stage);
      groups.clear();
      toolGroups.clear();
      continue;
    }
    const match = /^mcp__([^]+?)__(.+)$/i.exec(stage.call.name)
      ?? /^mcp:([^:]+):(.+)$/i.exec(stage.call.name);
    const groupKey = stage.presentation.kind === "mcp"
      ? `mcp:${match?.[1] ?? stage.call.name}` : `tool:${stage.call.name}`;
    let group = groups.get(groupKey);
    if (!group) {
      group = {
        kind: "calls", key: stage.call.id,
        integrationName: stage.presentation.kind === "mcp" ? stage.presentation.integrationName : null,
        tools: [], count: 0,
      };
      groups.set(groupKey, group);
      rows.push(group);
    }
    let tool = toolGroups.get(stage.call.name);
    if (!tool) {
      tool = { key: stage.call.id, stages: [] };
      toolGroups.set(stage.call.name, tool);
      group.tools.push(tool);
    }
    tool.stages.push(stage);
    group.count += 1;
  }
  return rows;
}

export function formatToolPayload(value: string): { language: "json" | "text"; content: string } {
  try {
    return { language: "json", content: JSON.stringify(JSON.parse(value) as unknown, null, 2) };
  } catch {
    // Interrupted streams and plain-text tool output must remain readable.
    return { language: "text", content: value };
  }
}

const knownToolNames: Readonly<Record<string, string>> = {
  selected_mcp: "调用所选 MCP 工具",
  read_evidence: "回读工具证据",
  list_project_files: "浏览项目目录",
  read_project_file: "读取项目源码",
  current_datetime: "日期时间查询",
  ls: "列出文件", read_file: "读取文件", write_file: "写入文件", edit_file: "编辑文件",
  glob: "匹配文件路径", grep: "搜索文件内容", execute: "沙盒执行", run_script: "运行脚本",
  project_edit: "整组编辑与验证",
  remember_repair: "保存已验证的替代方法",
  mcp__task_bash: "任务命令",
  mcp__task_writeback: "验证与写回",
};

function readableIdentifier(value: string): string {
  const readable = value.replace(/[_-]+/g, " ").trim();
  return readable || value;
}

function withoutInternalAliasHash(value: string): string {
  return value.replace(/_[0-9a-f]{4}$/i, "");
}

export function presentAgentTool(name: string): AgentToolPresentation {
  const doubleUnderscore = /^mcp__([^]+?)__(.+)$/i.exec(name);
  const colon = /^mcp:([^:]+):(.+)$/i.exec(name);
  const match = doubleUnderscore ?? colon;
  if (match?.[1] && match[2]) {
    const internalHashedAlias = doubleUnderscore !== null
      && /_[0-9a-f]{4}$/i.test(match[1])
      && /_[0-9a-f]{4}$/i.test(match[2]);
    const integrationIdentifier = internalHashedAlias
      ? withoutInternalAliasHash(match[1])
      : match[1];
    const toolIdentifier = internalHashedAlias
      ? withoutInternalAliasHash(match[2])
      : match[2];
    return {
      kind: "mcp",
      integrationName: readableIdentifier(
        integrationIdentifier.replace(/(?:_mcp|-mcp)$/i, ""),
      ),
      toolName: readableIdentifier(toolIdentifier),
    };
  }
  return { kind: "tool", toolName: knownToolNames[name] ?? readableIdentifier(name) };
}

// Planning calls update the composer through committed todo snapshots.
export function isVisibleAgentTool(call: AgentToolCall): boolean {
  return call.name !== "write_todos";
}

export function buildAgentExecutionStages(
  calls: AgentToolCall[],
  status: AiChatMessageStatus,
  taskStatus?: AiChatTaskStatus,
): AgentExecutionStage[] {
  return buildAgentExecutionLayout(calls, "", status, taskStatus).stages;
}

export function buildAgentExecutionLayout(
  calls: AgentToolCall[],
  content: string,
  status: AiChatMessageStatus,
  taskStatus?: AiChatTaskStatus,
): AgentExecutionLayout {
  const stages: AgentExecutionStage[] = [];
  let contentOffset = 0;

  const visibleCalls = calls.filter(isVisibleAgentTool);
  for (const call of visibleCalls) {
    const requestedOffset = typeof call.textOffsetUtf16 === "number"
      && Number.isSafeInteger(call.textOffsetUtf16)
      ? call.textOffsetUtf16
      : contentOffset;
    const callOffset = Math.min(content.length, Math.max(contentOffset, requestedOffset));
    const precedingText = content.slice(contentOffset, callOffset);
    if (precedingText.trim()) {
      stages.push({ kind: "text", content: precedingText });
    }
    stages.push({ kind: "tool", call, presentation: presentAgentTool(call.name) });
    contentOffset = callOffset;
  }

  const trailingText = content.slice(contentOffset);
  // Until completion this is another execution text segment, not a separate
  // result below the live status.
  const result = status === "completed" ? trailingText : "";
  if (status !== "completed" && trailingText.trim()) {
    stages.push({ kind: "text", content: trailingText });
  }

  if (status === "failed") return { stages: [...stages, { kind: "current", state: "failed" }], result };
  if (status === "cancelled") {
    return { stages: [...stages, { kind: "current", state: "cancelled" }], result };
  }
  if (status !== "streaming" || visibleCalls.some((call) => call.status === "running")) {
    return { stages, result };
  }

  const state = taskStatus === "paused" ? "paused"
    : taskStatus === "pausing" ? "pausing"
      : taskStatus === "cancelling" ? "cancelling"
        : "thinking";
  // Visible text already signals progress. A new tool boundary consumes this
  // trailing segment and allows the waiting indicator to appear again.
  if (state === "thinking" && trailingText.trim()) return { stages, result };
  return { stages: [...stages, { kind: "current", state }], result };
}

export function agentToolStageLabel(
  call: AgentToolCall,
  presentation: AgentToolPresentation,
): string {
  if (presentation.kind === "mcp") {
    const target = `${presentation.integrationName} 集成的 ${presentation.toolName}`;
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
    failed: "本轮执行已中断",
    cancelled: "任务已终止",
  }[stage.state];
}
