import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import type {
  AgentReplySurface,
  AgentToolCall,
  AiChatMessageStatus,
  AiChatTaskStatus,
} from "../../lib/ipc/bindings";
import type { ReasoningSegment } from "./reasoning-stream";

export type AgentToolPresentation =
  | { kind: "tool"; toolName: string }
  | { kind: "mcp"; integrationName: string; toolName: string };

export type AgentActivityIconName = "call-tool" | "run-command" | "code-thinking" | "memory"
  | "search-files" | "web-search" | "edit-files" | "list-files" | "read-file" | "code-searching"
  | "read-skill" | "image-generation" | "image-scanning" | "approved" | "denied" | "mcp";

export type ToolStageModel = {
  kind: "tool";
  call: AgentToolCall;
  icon: AgentActivityIconName;
  label: string;
  runningLabel: string;
  command?: string;
  mcpTarget?: string;
  mcpNames?: { service: string; tool: string };
  mcpOperation?: string | null;
  displayArguments?: string;
  delegation?: SubagentAssignment & { tools: ToolStageModel[] };
  file?: { verb: string; name: string; path: string };
};

export type AgentExecutionStage =
  | ToolStageModel
  | { kind: "operations"; tools: [ToolStageModel, ToolStageModel, ...ToolStageModel[]] }
  | { kind: "text"; content: string }
  | { kind: "surface"; item: AgentReplySurface }
  | { kind: "reasoning"; id: string; content: string }
  | {
      kind: "current";
      state: "starting" | "thinking" | "pausing" | "paused" | "cancelling" | "failed" | "cancelled";
    };

export type AgentExecutionLayout = {
  stages: AgentExecutionStage[];
  result: string;
};

export function formatToolPayload(value: string): { language: "json" | "text"; content: string } {
  try {
    return { language: "json", content: stripUserSkillPrefix(JSON.stringify(JSON.parse(value) as unknown, null, 2)) };
  } catch {
    // Interrupted streams and plain-text tool output must remain readable.
    return { language: "text", content: stripUserSkillPrefix(value) };
  }
}

function readableIdentifier(value: string): string {
  const readable = value.replace(/[_-]+/g, " ").trim();
  return readable || value;
}

export function presentAgentTool(name: string): AgentToolPresentation {
  const match = /^mcp__(.{1,16}?)_[0-9a-f]{4}__(.{1,29})_[0-9a-f]{4}$/i.exec(name)
    ?? /^mcp__(.+?)__(.+)$/i.exec(name) ?? /^mcp:([^:]+):(.+)$/i.exec(name);
  if (match?.[1] && match[2]) {
    return {
      kind: "mcp",
      integrationName: readableIdentifier(
        match[1].replace(/(?:_mcp|-mcp)$/i, ""),
      ),
      toolName: match[2],
    };
  }
  return { kind: "tool", toolName: lookupActivity(name.toLowerCase())?.[1] ?? readableIdentifier(name) };
}

// Planning and evidence retrieval are represented by todo snapshots and tool receipts.
export function isVisibleAgentTool(call: AgentToolCall): boolean {
  return call.name !== "write_todos" && call.name !== "read_evidence" && call.name !== "render_ui";
}

export function latestAgentFileChange(calls: AgentToolCall[]) {
  for (let i = calls.length - 1; i >= 0; i--) {
    const call = calls[i];
    if (call?.changeSummary) return { callId: call.id, summary: call.changeSummary };
  }
  return null;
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
  reasoningSegments: readonly ReasoningSegment[] = [],
  replySurfaces: readonly AgentReplySurface[] = [],
): AgentExecutionLayout {
  const stages: AgentExecutionStage[] = [];
  let contentOffset = 0;
  let reasoningIndex = 0;
  let surfaceIndex = 0;

  const pushTextThrough = (offset: number) => {
    let boundary = Math.min(content.length, Math.max(contentOffset, offset));
    // A replacement text snapshot can be shorter or have a different surrogate pair layout.
    const nextUnit = content.charCodeAt(boundary);
    const previousUnit = content.charCodeAt(boundary - 1);
    if (nextUnit >= 0xdc00 && nextUnit <= 0xdfff && previousUnit >= 0xd800 && previousUnit <= 0xdbff) boundary--;
    const text = content.slice(contentOffset, boundary);
    if (text.trim()) stages.push({ kind: "text", content: text });
    contentOffset = boundary;
  };

  const pushReasoningThrough = (toolCount: number, textOffset: number) => {
    for (
      let seg = reasoningSegments[reasoningIndex];
      seg && seg.toolCount <= toolCount && seg.textOffsetUtf16 <= textOffset;
      seg = reasoningSegments[++reasoningIndex]
    ) {
      if (!seg.raw.trim()) continue;
      pushTextThrough(seg.textOffsetUtf16);
      stages.push({ kind: "reasoning", id: seg.id, content: seg.raw });
    }
  };

  const pushSurfacesThrough = (toolCount: number) => {
    while (replySurfaces[surfaceIndex] && replySurfaces[surfaceIndex]!.toolCount <= toolCount) {
      const item = replySurfaces[surfaceIndex++]!;
      pushReasoningThrough(item.toolCount, item.textOffsetUtf16);
      pushTextThrough(item.textOffsetUtf16);
      stages.push({ kind: "surface", item });
    }
  };

  const visibleCalls = calls.filter(isVisibleAgentTool);
  const delegates = new Map<string, ToolStageModel>();
  for (const call of visibleCalls) {
    const assignment = delegationAssignment(call);
    if (assignment) {
      const stage = describeTool(call);
      stage.delegation = { ...assignment, tools: [] };
      delegates.set(call.id, stage);
    }
  }
  for (const [index, call] of calls.entries()) {
    pushSurfacesThrough(index);
    const offset = call.textOffsetUtf16;
    const hasOffset = typeof offset === "number" && Number.isSafeInteger(offset);
    pushReasoningThrough(index, hasOffset ? offset : content.length);
    if (!isVisibleAgentTool(call)) continue;
    const parent = call.parentCallId && delegates.get(call.parentCallId)?.delegation;
    if (parent) {
      parent.tools.push(describeTool(call));
      continue;
    }
    pushTextThrough(hasOffset ? offset : contentOffset);
    const tool = delegates.get(call.id) ?? describeTool(call);
    const previous = stages.at(-1);
    const previousTool = previous?.kind === "operations" ? previous.tools[0]
      : previous?.kind === "tool" ? previous : undefined;
    // Without recorded offsets, a legacy transcript cannot establish a shared prose boundary.
    if (previousTool && (!content || (hasOffset && typeof previousTool.call.textOffsetUtf16 === "number"))
      && sameOperation(previousTool, tool)) {
      if (previous?.kind === "operations") previous.tools.push(tool);
      else stages[stages.length - 1] = { kind: "operations", tools: [previousTool, tool] };
    } else {
      stages.push(tool);
    }
  }
  pushSurfacesThrough(Number.POSITIVE_INFINITY);
  pushReasoningThrough(Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY);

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
  if (status !== "streaming") return { stages, result };

  const state = taskStatus === "paused" ? "paused"
    : taskStatus === "pausing" ? "pausing"
      : taskStatus === "cancelling" ? "cancelling"
        : !calls.length && !content.trim() ? "starting" : "thinking";
  if (state === "thinking" && visibleCalls.some(call => call.status === "running")) return { stages, result };
  // Visible text already signals progress. A new tool boundary consumes this
  // trailing segment and allows the waiting indicator to appear again.
  if (state === "thinking" && trailingText.trim()) return { stages, result };
  return { stages: [...stages, { kind: "current", state }], result };
}

const activities: Readonly<Record<string, readonly [AgentActivityIconName, string]>> = {
  ls: ["list-files", "列出文件"], list_project_files: ["list-files", "浏览项目目录"],
  glob: ["code-searching", "匹配文件路径"], grep: ["search-files", "搜索文件内容"],
  task: ["code-searching", "检索上下文"],
  spawn_agent: ["code-searching", "创建子智能体"],
  followup_task: ["call-tool", "追加任务"],
  send_message: ["call-tool", "补充消息"],
  list_agents: ["list-files", "查询子智能体"],
  wait_agent: ["code-thinking", "等待子智能体"],
  interrupt_agent: ["call-tool", "中断子智能体"],
  code_search: ["code-searching", "搜索代码"], search_files: ["code-searching", "搜索文件"],
  read_file: ["read-file", "读取文件"], read_project_file: ["read-file", "读取项目源码"],
  read_thread_reference: ["read-file", "读取会话引用"],
  create_file: ["edit-files", "创建文件"], write_file: ["edit-files", "写入文件"], edit_file: ["edit-files", "编辑文件"],
  project_edit: ["edit-files", "编辑与验证文件"], mcp__task_writeback: ["edit-files", "验证与写回"],
  apply_patch: ["edit-files", "编辑文件"], mcp__task_bash: ["run-command", "运行命令"],
  run_command: ["run-command", "运行命令"], exec_command: ["run-command", "运行命令"],
  ssh_bash: ["run-command", "执行 SSH 操作"],
  run_script: ["code-thinking", "运行脚本"], code_interpreter: ["code-thinking", "执行代码"],
  execute_code: ["code-thinking", "执行代码"], sandbox_execute: ["code-thinking", "运行命令"],
  remember_repair: ["memory", "保存已验证的替代方法"], update_memory: ["memory", "更新记忆"],
  read_memory: ["memory", "读取记忆"], use_memory: ["memory", "使用记忆"],
  search_memory: ["memory", "检索记忆"], write_memory: ["memory", "写入记忆"],
  knowledge_search: ["search-files", "检索知识库"],
  web_preview: ["web-search", "网页预览"],
  web_search: ["web-search", "搜索网页"], web_search_call: ["web-search", "搜索网页"],
  extract_archive: ["read-file", "解压附件"],
  search_web: ["web-search", "搜索网页"], web_search_preview: ["web-search", "搜索网页"],
  read_skill: ["read-skill", "阅读技能"], skill: ["read-skill", "调用技能"],
  invoke_skill: ["read-skill", "调用技能"], call_skill: ["read-skill", "调用技能"],
  image_generation: ["image-generation", "生成图片"],
  view_image: ["image-scanning", "查看图片"], analyze_image: ["image-scanning", "分析图片"],
  selected_mcp: ["mcp", "调用 MCP 工具"], manage_mcp: ["mcp", "管理 MCP 服务"],
  create_scheduled_task: ["call-tool", "创建定时任务"],
  ask_user_question: ["call-tool", "询问用户问题"],
};

function lookupActivity(name: string) {
  return Object.hasOwn(activities, name) ? activities[name] : undefined;
}

const commandTools = new Set(["execute", "exec_command", "run_command", "sandbox_execute", "mcp__task_bash"]);

function sameOperation(first: ToolStageModel, next: ToolStageModel) {
  if (first.delegation || next.delegation || first.call.name === "skills" || next.call.name === "skills") return false;
  if (first.call.name === "execute" && next.call.name === "execute") {
    const runtime = (tool: ToolStageModel) => toolArguments(tool.call.arguments)?.runtime ?? "wsl-bash";
    if (runtime(first) !== runtime(next)) return false;
  }
  if (first.mcpTarget || next.mcpTarget) return first.mcpTarget === next.mcpTarget;
  return first.call.name === next.call.name && first.icon === next.icon
    && (first.file?.verb ?? first.label) === (next.file?.verb ?? next.label)
    && first.mcpOperation !== null && first.mcpOperation === next.mcpOperation;
}

export function summarizeOperations(tools: Extract<AgentExecutionStage, { kind: "operations" }>["tools"], live = false) {
  const first = tools[0];
  const active = live && tools.some(tool => tool.call.status === "running");
  if (first.mcpNames) return active ? `正在调用 ${first.mcpNames.service}` : first.mcpNames.service;
  if (!first.file) return active ? first.runningLabel : first.label;

  const files = new Map<string, string>();
  for (const { file } of tools) {
    if (file) files.set(file.path, file.name);
  }
  const seen = new Set<string>();
  const ambiguous = new Set<string>();
  for (const name of files.values()) {
    if (seen.has(name)) ambiguous.add(name);
    seen.add(name);
  }
  const names = [...files].map(([path, name]) => ambiguous.has(name) ? path : name);
  return (active ? "正在" : "") + first.file.verb + " " + names.join("、");
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown> : undefined;
}

function toolArguments(json: string): Record<string, unknown> | undefined {
  try {
    return asRecord(JSON.parse(json));
  } catch {
    return undefined;
  }
}

const skillActions = new Map([
  ["activate", "加载 Skill"], ["browse", "浏览网页"], ["read", "读取资源"], ["run", "运行命令"],
  ["inspect", "查看详情"], ["doctor", "诊断 Skill"], ["install", "安装 Skill"],
  ["update", "更新 Skill"], ["remove", "卸载 Skill"], ["check", "检查更新"],
  ["search", "搜索 Skill"], ["list", "列出 Skill"], ["reload", "重新加载 Skill"],
  ["deviceLogin", "设备授权"], ["status", "查看脚本状态"], ["cancel", "取消脚本"],
]);

function quoteScriptArgument(value: string): string {
  return /^[a-z0-9_/.=-]+$/iu.test(value) ? value : "'" + value.replace(/'/gu, "'\"'\"'") + "'";
}

function describeSkill(call: AgentToolCall): ToolStageModel {
  const args = toolArguments(call.arguments);
  const request = asRecord(args?.request) ?? args;
  const receipt = call.output ? toolArguments(call.output) : undefined;
  const action = typeof request?.action === "string" ? request.action : "";
  const id = receipt?.skillId ?? request?.id ?? request?.name ?? request?.provider;
  const skillName = typeof id === "string" ? id.split("/").at(-1) : undefined;
  let operation = skillActions.get(action) ?? "使用 Skill";
  if (action === "browse" && request?.screenshot === true) operation = "浏览网页并截图";
  if (action === "read" && typeof request?.path === "string") operation += " " + request.path;
  const script = request?.script;
  let command: string | undefined;
  if (action === "run" && typeof script === "string") {
    const extension = script.split(".").at(-1);
    const program = extension === "py" ? "/usr/bin/python3" : extension === "sh" ? "/bin/bash"
      : extension && ["js", "mjs", "cjs"].includes(extension) ? "/usr/local/bin/node" : undefined;
    const path = typeof receipt?.scriptPath === "string" ? receipt.scriptPath : script;
    const args = request?.args;
    const argv = Array.isArray(args) ? args.filter((arg): arg is string => typeof arg === "string") : [];
    command = [...(program ? [program, "--"] : []), path, ...argv].map(quoteScriptArgument).join(" ");
  }
  const label = skillName ? [skillName, operation].join(" · ") : operation;
  const runningLabel = skillName ? [skillName, "正在" + operation].join(" · ") : "正在" + operation;
  return { kind: "tool", call, icon: command ? "run-command" : "read-skill", label, runningLabel, ...(command && { command }) };
}

function managedMcpOperation(request: Record<string, unknown> | undefined): string | null {
  if (!request) return null;
  if (request.action === "call") return typeof request.tool === "string" ? "call:" + request.tool : null;
  if (request.action === "setEnabled") return typeof request.enabled === "boolean" ? "setEnabled:" + request.enabled : null;
  return typeof request.action === "string" ? request.action : null;
}

function writeVerb(call: AgentToolCall, path: string) {
  if (call.status === "completed" && call.output) {
    try {
      const receipt: unknown = JSON.parse(call.output);
      if (!receipt || typeof receipt !== "object") return "写入";
      let action: unknown = "fileAction" in receipt ? receipt.fileAction : undefined;
      if (!action && "operations" in receipt && Array.isArray(receipt.operations)) {
        const entries: unknown[] = receipt.operations;
        const entry = entries.find(item => item && typeof item === "object" && "path" in item && item.path === path);
        if (entry && typeof entry === "object" && "operation" in entry) action = entry.operation;
      }
      if (action === "create") return "创建";
      if (action === "modify") return "编辑";
    } catch { /* Legacy calls may have only a text receipt. */ }
  }
  return "写入";
}

const delegationRoles = new Map([
  ["context-reader", "上下文子智能体"], ["researcher", "调研子智能体"],
  ["verifier", "复核子智能体"], ["general-purpose", "通用子智能体"],
]);

export function isSubagentCall(call: AgentToolCall): boolean {
  return delegationAssignment(call) !== null;
}

export function countSubagentCalls(calls: readonly AgentToolCall[]): number {
  let count = 0;
  for (const call of calls) {
    if (isSubagentCall(call)) count += 1;
  }
  return count;
}

type SubagentAssignment = {
  title: string;
  objective: string;
  mode?: "fork" | "isolated";
};

export function delegationAssignment(call: AgentToolCall): SubagentAssignment | null {
  if (!call.id.startsWith("subagent:") || (call.name !== "task" && call.name !== "spawn_agent")) return null;
  const args = toolArguments(call.arguments);
  if (!args || typeof args.description !== "string") return null;
  const title = typeof args.name === "string" ? stripUserSkillPrefix(args.name).trim() : "";
  if (call.name === "spawn_agent") {
    const mode = asRecord(args.context)?.mode;
    const objective = stripUserSkillPrefix(args.description).trim();
    if (!title || !objective || (mode !== "fork" && mode !== "isolated")) return null;
    return { title, objective, mode };
  }
  const role = typeof args.subagent_type === "string" && delegationRoles.get(args.subagent_type);
  const legacy = args.description.split(/\r?\n/u).map(line => line.trim())
    .find(line => line && !line.startsWith("Skills:"));
  const summary = typeof args.summary === "string" ? args.summary.trim() : "";
  const objective = summary || Array.from(legacy ?? "").slice(0, 160).join("");
  return role && objective ? { title: title || role, objective: stripUserSkillPrefix(objective) } : null;
}

export function subagentToolRows(
  messages: readonly { conversationId: string; toolCalls: readonly AgentToolCall[] }[],
  conversationId: string,
  parentCallId: string | null | undefined,
  archived: readonly AgentToolCall[] = [],
) {
  if (!parentCallId) return [];
  const matches = (call: AgentToolCall) => call.parentCallId === parentCallId && isVisibleAgentTool(call);
  const receipts = messages.flatMap(message => message.conversationId === conversationId
    ? message.toolCalls.filter(matches) : []);
  return (receipts.length ? receipts : archived.filter(matches)).map(describeTool);
}

function describeTool(call: AgentToolCall): ToolStageModel {
  const name = call.name.toLowerCase();
  if (name === "skills") return describeSkill(call);
  const selectedMcp = name === "selected_mcp";
  const request = selectedMcp || name === "manage_mcp" ? asRecord(toolArguments(call.arguments)?.request) : undefined;
  const target = selectedMcp ? (typeof request?.target === "string" ? request.target : undefined) : call.name;
  const presentation = presentAgentTool(target ?? call.name);
  if (presentation.kind === "mcp" || call.mcpTool) {
    const serviceName = call.mcpTool?.serviceName ?? (presentation.kind === "mcp" ? presentation.integrationName : "MCP");
    const service = /(?:^|\s)MCP$/i.test(serviceName) ? serviceName : `${serviceName} MCP`;
    const tool = call.mcpTool?.toolName ?? presentation.toolName;
    const label = `${service} · ${tool}`;
    const input = selectedMcp ? request?.input : undefined;
    const displayArguments = input && typeof input === "object" && !Array.isArray(input) ? JSON.stringify(input) : undefined;
    return {
      kind: "tool", call, icon: "mcp", label, mcpNames: { service, tool }, runningLabel: `正在调用 ${label}`,
      ...(target && { mcpTarget: target }), ...(displayArguments && { displayArguments }),
    };
  }

  const activity = lookupActivity(name);
  let [icon, label] = activity ?? ["call-tool", presentation.toolName];
  let file: ToolStageModel["file"];
  let command: string | undefined;
  const isCommand = commandTools.has(name);
  if (isCommand || icon === "read-file" || icon === "edit-files") {
    const args = toolArguments(call.arguments) ?? {};
    const path = args.file_path ?? args.filePath ?? args.path;
    if (isCommand) {
      if (typeof args.command === "string" && args.command.trim()) command = args.command;
      if (name === "execute") {
        const windows = args.runtime === "windows-cmd" || args.runtime === "windows-powershell" || args.runtime === "windows-pwsh";
        [icon, label] = [windows ? "run-command" : "code-thinking", "运行命令"];
      }
    } else if (typeof path === "string") {
      if (icon === "read-file" && /(?:^|[\\/])SKILL\.md$/i.test(path)) [icon, label] = ["read-skill", "阅读技能"];
      else if (/(?:^|[\\/])(?:MEMORY\.md$|memories[\\/])/i.test(path))
        [icon, label] = ["memory", icon === "read-file" ? "读取记忆" : "更新记忆"];
      else if (icon === "read-file" && /\.(?:png|jpe?g|gif|webp|heic|heif|avif|bmp|ico|svg)$/i.test(path))
        [icon, label] = ["image-scanning", "查看图片"];
      const filename = path.split(/[\\/]/).filter(Boolean).at(-1);
      if (filename) {
        const verb = name === "write_file" ? writeVerb(call, path) : name === "create_file" ? "创建"
          : icon === "read-file" ? "读取" : icon === "edit-files" ? "编辑" : label;
        file = { verb, name: filename, path };
        label = verb + " " + filename;
      }
    }
  }
  const runningLabel = activity || name === "execute" ? `正在${label}` : `正在调用 ${label}`;
  const tool: ToolStageModel = {
    kind: "tool", call, icon, label, runningLabel, ...(file && { file }), ...(command && { command }),
  };
  if (selectedMcp) tool.mcpOperation = null;
  if (name === "manage_mcp") tool.mcpOperation = managedMcpOperation(request);
  return tool;
}

export function currentStageLabel(stage: Extract<AgentExecutionStage, { kind: "current" }>): string {
  return {
    starting: "已收到消息，正在准备回复…",
    thinking: "正在思考",
    pausing: "正在暂停，等待当前步骤结束…",
    paused: "Agent 已暂停",
    cancelling: "正在终止…",
    failed: "本轮已暂停",
    cancelled: "任务已终止",
  }[stage.state];
}
