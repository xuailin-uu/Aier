import { AsyncLocalStorage } from "node:async_hooks";
import { randomUUID } from "node:crypto";
import { z } from "zod";

import parameterCatalog from "./runtime-parameters.json" with { type: "json" };

export const MODEL_TIMEOUT_MS = parameterCatalog.MODEL_TIMEOUT_S.default * 1000;
type ParameterKey = keyof typeof parameterCatalog;
type OptionalParameter = "MAX_SUBAGENTS" | "MAX_TOOL_BATCH" | "STANDARD_TASK_CHARS" | "ADVANCED_TASK_CHARS";
const parameterKeys = Object.keys(parameterCatalog) as ParameterKey[];
export const runtimeParameters = z.strictObject(Object.fromEntries(parameterKeys.map(key => {
  const spec = parameterCatalog[key];
  const field = z.int().min(spec.min).max(spec.max);
  return [key, spec.default === null ? field.optional() : field.default(spec.default)];
})) as Record<Exclude<ParameterKey, OptionalParameter>, z.ZodDefault<z.ZodInt>> &
  Record<OptionalParameter, z.ZodOptional<z.ZodInt>>)
  .refine(values => (values.STANDARD_TASK_CHARS ?? 0) <= (values.ADVANCED_TASK_CHARS ?? Infinity));
export const runtimeDefaults = runtimeParameters.parse({});
export const TRACE_CHUNK_THRESHOLD = 64 * 1024 * 1024;
export const TOOL_ARGUMENT_LIMIT = 2 * 1024 * 1024;
export const RESULT_LIMIT = 200 * 1024 * 1024;
// Rust uses this deadline for unattended runs when no timeout was configured.
const UNATTENDED_QUESTION_MS = 360_000;
export const MCP_MANAGEMENT_REPLY_MS = 660_000;
// GitHub writes through selected MCP tools can wait for a host confirmation.
// Collection and readback follow execution. Windows can also wait for host approval.
const commandReturnGraceMs = 35_000;
const commandApprovalGraceMs = 60_000;
// Node timers round an out-of-range delay down to 1 ms. Keep the full reply
// interval representable even for an explicit command timeout.
export const COMMAND_TIMEOUT_MAX_MS = 0x7fff_ffff - commandReturnGraceMs - commandApprovalGraceMs;

export const PROJECT_GIT_REPLY_MS = 114_000;
export const TOOL_RETRY = "Tool result exceeds the available size budget. Narrow the query, request fewer fields or use pagination, then retry. Do not repeat the same arguments. Do not replay operations with side effects; explain the limitation if a safe retry is unavailable.";

const fileData = z.string().regex(/^data:[a-z0-9.+/-]+;base64,desktop-attachment-[a-f0-9]{64}-\d+$/u);
const contentBlock = z.discriminatedUnion("type", [
  z.object({ type: z.literal("text"), text: z.string() }),
  z.object({ type: z.literal("input_file"), filename: z.string(), file_data: fileData }),
  z.object({ type: z.literal("file"), file: z.object({ filename: z.string(), file_data: fileData }) }),
  z.object({ type: z.literal("image_url"), image_url: z.object({ url: z.string() }) }),
]);
export const contextParts = z.strictObject({
  system: z.uint32(), tools: z.uint32(), files: z.uint32(), chat: z.uint32(), memory: z.uint32(),
});
export type ContextParts = z.infer<typeof contextParts>;
const mcpTools = z.array(z.strictObject({
    name: z.string().regex(/^mcp__[A-Za-z0-9_-]{1,59}$/),
    serviceName: z.string().optional(),
    toolName: z.string().optional(),
    description: z.string(),
    inputSchema: z.record(z.string(), z.unknown()),
    deferred: z.literal(true).optional(),
  })).default([]);
const projectContext = z.strictObject({ context: z.string(), timezone: z.string().max(64).nullable(),
  writable: z.boolean().optional(), git: z.strictObject({
    kind: z.enum(["worktree", "linkedOrUnsupported", "directory"]),
    files: z.array(z.enum([".gitignore", ".gitattributes", ".gitmodules"])).max(3),
  }).nullish() });
const unavailableMcp = z.array(z.tuple([z.string().max(128), z.string().max(128)])).optional();
export const projectPreparation = projectContext.extend({ mcpTools, unavailableMcp, mcpManagement: z.boolean().optional(), skillsEnabled: z.boolean().optional() });
export type ProjectPreparation = z.infer<typeof projectPreparation>;
const modelConnection = z.strictObject({
  callSlot: z.uint32().optional(),
  model: z.string().min(1), baseUrl: z.url(), apiKey: z.string(),
  format: z.enum(["chatCompletions", "responses", "anthropicMessages", "gemini"]),
  oauth: z.strictObject({ service: z.enum(["codex", "claude", "antigravity", "xai"]), project: z.string().nullable() }).optional(),
  parameters: z.record(z.string(), z.unknown()),
  supportsVision: z.boolean().optional(),
  contextLimit: z.int().positive(),
  contextFromModelProfile: z.boolean().optional(),
});
export const configuration = z.strictObject({
  project: projectContext.extend({ tempDirectory: z.string().min(1).max(32768) }).nullish(),
  runtimeParameters: runtimeParameters.prefault({}),
  modelTimeoutMs: z.int().positive().optional(),
  ...modelConnection.shape,
  userInstructions: z.string().max(8192).optional(),
  delegationModels: z.strictObject({
    light: modelConnection.optional(),
    standard: modelConnection.optional(),
    advanced: modelConnection.optional(),
  }).optional(),
  unavailableDelegationModels: z.array(z.enum(["light", "standard", "advanced"])).optional(),
  hostedTools: z.array(z.looseObject({ type: z.enum(["image_generation", "web_search", "web_search_preview"]) })).max(32).optional(),
  // Trusted startup override for new tasks. Recovery follows the saved checkpoint protocol.
  subagentProtocol: z.literal(1).optional(),
  toolProtocol: z.enum(["legacy", "concise"]).optional(),
  session: z.strictObject({ thread: z.uuid(), task: z.uuid().optional(), resume: z.boolean(), savedImages: z.uint32().optional() }).optional(),
  benchmarkBudget: z.strictObject({ modelCalls: z.int().min(0).max(24), toolDispatches: z.int().min(0).max(20),
    inputTokens: z.int().nonnegative(), outputTokens: z.int().nonnegative() }).optional(),
  developmentUsage: z.strictObject({ modelCalls: z.int().nonnegative(), toolDispatches: z.int().nonnegative(),
    inputTokens: z.int().nonnegative(), outputTokens: z.int().nonnegative() }).optional(),
  traceContents: z.boolean().optional(),
  hasConversationSummary: z.boolean().optional(),
  unavailableMcp,
  teamSource: z.boolean().optional(),
  teamRead: z.boolean().optional(),
  teamPageReview: z.boolean().optional(),
  desktopMemory: z.boolean().optional(),
  archiveAccess: z.boolean().optional(),
  threadReferences: z.array(z.strictObject({
    id: z.guid(),
    status: z.enum(["available", "noProject", "unavailable"]),
  })).default([]),
  commandAutoBackground: z.literal(true).optional(),
  steering: z.boolean().optional(),
  mcpManagement: z.boolean().optional(),
  windowsShell: z.boolean().optional(),
  remoteProject: z.strictObject({
    host: z.string(), port: z.int().min(1).max(65535), username: z.string(), directory: z.string(),
  }).optional(),
  scheduledRun: z.boolean().optional(),
  delegationWebSearch: z.boolean().optional(),
  desktopWebSearch: z.boolean().optional(),
  knowledgeSearch: z.boolean().optional(),
  knowledgeTurn: z.strictObject({
    question: z.string(),
    citations: z.array(z.number().int().positive()),
  }).optional(),
  renderUiEnabled: z.boolean().optional(),
  skillsEnabled: z.boolean().optional(),
  securityReviewPrompt: z.string().min(1).max(16_384).optional(),
  planModePrompt: z.string().min(1).max(16_384).optional(),
  messages: z.array(z.object({
    contextParts: contextParts.optional(),
    role: z.enum(["user", "assistant", "system"]),
    content: z.union([z.string(), z.array(contentBlock)]),
  })).min(1),
  mcpTools,
}).transform((config, ctx) => {
  const timeout = config.runtimeParameters.MODEL_TIMEOUT_S * 1000;
  if ((config.modelTimeoutMs ?? 0) > timeout) {
    ctx.addIssue({ code: "custom", message: "Model timeout exceeds the configured limit" });
    return z.NEVER;
  }
  return { ...config, modelTimeoutMs: config.modelTimeoutMs ?? timeout };
});
export type Configuration = z.infer<typeof configuration>;
export type Emit = (frame: Record<string, unknown>) => Promise<void>;

const reply = z.strictObject({ id: z.string(), output: z.string(), isError: z.boolean() });
const storageReply = z.union([
  z.strictObject({ id: z.uuid(), value: z.unknown() }),
  z.strictObject({ id: z.uuid(), error: z.string() }),
]);
const controlFrame = z.union([z.strictObject({ storageResult: storageReply }), z.strictObject({ paused: z.boolean() }), z.strictObject({ questionResult: reply }), z.strictObject({ mcpResult: reply }), z.strictObject({ sandboxResult: reply })]);
type Reply = z.infer<typeof reply>;

export type BudgetLimit = {
  dimension: "model_calls" | "tool_dispatches" | "input_tokens" | "output_tokens" | "wall_clock";
  used: number;
  limit: number;
};

export class AgentFailure extends Error {
  constructor(readonly code: string, readonly budget?: readonly BudgetLimit[], options?: ErrorOptions) { super(code, options); }
}

const controlFailureCodes = new Set([
  "ai.cancelled", "app.shutting_down", "ai.agent_protocol_error", "ai.agent_frame_too_large", "ai.agent_checkpoint_invalid",
  "ai.agent_checkpoint_missing", "ai.agent_checkpoint_timeout", "ai.agent_task_mismatch", "ai.agent_storage_limit",
]);

export function isControlFailure(error: unknown): boolean {
  return controlFailureCodes.has(errorCode(error)) || (error instanceof AgentFailure && error.code === "ai.agent_step_limit");
}

export function budgetFailure(counters: readonly BudgetLimit[]): AgentFailure | undefined {
  const exhausted = counters.filter(counter => counter.used >= counter.limit);
  return exhausted.length ? new AgentFailure("ai.agent_step_limit", exhausted) : undefined;
}

// SDKs may wrap an HTTP error, use a provider code as Error.name, or nest it in error/cause.
const providerReasons = new Map<string, string>([
  ["context_length_exceeded", "ai.context_length_exceeded"], ["context_window_exceeded", "ai.context_length_exceeded"],
  ["ContextOverflowError", "ai.context_length_exceeded"], ["MODEL_NOT_FOUND", "ai.model_not_found"],
  ["model_not_found", "ai.model_not_found"], ["insufficient_quota", "ai.insufficient_quota"], ["organization_spend_limit_exceeded", "ai.insufficient_quota"],
  ["unsupported_file_type", "ai.unsupported_media"], ["unsupported_image", "ai.unsupported_media"],
  ["content_filter", "ai.content_filtered"], ["content_policy_violation", "ai.content_filtered"],
  ["unsupported_parameter", "ai.unsupported_parameter"], ["unsupported_value", "ai.unsupported_parameter"],
  ["invalid_api_key", "ai.authentication_failed"], ["authentication_error", "ai.authentication_failed"],
  ["rate_limit_exceeded", "ai.rate_limited"], ["rate_limit_error", "ai.rate_limited"],
  ["server_error", "ai.provider_unavailable"], ["overloaded_error", "ai.provider_unavailable"],
  ["INVALID_TOOL_RESULTS", "ai.agent_tool_result_invalid"], ["GraphRecursionError", "ai.agent_step_limit"],
  ["TimeoutError", "ai.agent_timeout"], ["APIConnectionTimeoutError", "ai.agent_timeout"],
  ["ETIMEDOUT", "ai.agent_timeout"], ["ECONNRESET", "ai.network_failed"], ["ENOTFOUND", "ai.model_dns_failed"],
  ["EAI_AGAIN", "ai.model_dns_failed"], ["ECONNREFUSED", "ai.network_failed"], ["UND_ERR_SOCKET", "ai.network_failed"],
  ["UND_ERR_RES_CONTENT_LENGTH_MISMATCH", "ai.network_failed"], ["ENETUNREACH", "ai.network_failed"], ["EHOSTUNREACH", "ai.network_failed"], ["UND_ERR_CONNECT_TIMEOUT", "ai.agent_timeout"],
]);
const exceptionKinds = new Set(["TimeoutError", "APIConnectionTimeoutError", "APIConnectionError", "BadRequestError",
  "AuthenticationError", "PermissionDeniedError", "RateLimitError", "InternalServerError", "SyntaxError", "TypeError",
  "GraphRecursionError", "ContextOverflowError", "FetchError"]);

// Some compatible providers return only a message. Recognize known wording locally and emit a stable code.
function messageReason(message: unknown) {
  if (typeof message !== "string") return undefined;
  const prefix = message.slice(0, 512);
  if (/you exceeded your current quota|insufficient (?:quota|credits)|credit balance is too low/i.test(prefix)) return "ai.insufficient_quota";
  if (/maximum context length|exceeds the context window|input tokens exceed the configured limit/i.test(prefix)) return "ai.context_length_exceeded";
  if (/image exceeds [\d.]+\s*(?:MB|MiB) maximum/i.test(prefix)) return "ai.image_payload_too_large";
  if (/unsupported (?:file type|media type|image format)|does not support (?:image|file|pdf) inputs/i.test(prefix)) return "ai.unsupported_media";
  if (/invalid (?:json )?schema for (?:function|tool)|tools?\[\d+\].*parameters|invalid (?:function|tool) (?:schema|parameters)/i.test(prefix)) return "ai.invalid_tool_schema";
  if (/no endpoints found .*tool|(?:tool use|tool calls?|function calling) (?:is |are )?not supported|does not support (?:tool|function calling)/i.test(prefix)) return "ai.unsupported_tools";
  if (/(?:reasoning_content|reasoning_details|thought.signature).*(?:missing|required|must)|missing.*thought.signature/i.test(prefix)) return "ai.missing_reasoning";
  if (/unsupported parameter|does not support (?:the |this )?parameter/i.test(prefix)) return "ai.unsupported_parameter";
  return undefined;
}

function errorInfo(value: unknown) {
  const seen = new Set<object>();
  const pending = [value];
  let status: number | undefined, reason: string | undefined, knownMessage: string | undefined;
  let name = "unknown", network = false;
  // Inspect only standard error fields. Never serialize arbitrary names, messages, stacks or response bodies.
  while (pending.length && seen.size < 8) {
    const item = pending.shift();
    if (!item || typeof item !== "object" || seen.has(item)) continue;
    seen.add(item);
    if (item instanceof AgentFailure) reason ??= item.code;
    const fields = item as Record<string, unknown>;
    const http = fields.status ?? fields.statusCode;
    if (typeof http === "number" && Number.isInteger(http) && http >= 100 && http < 600) status ??= http;
    for (const key of [fields.code, fields.type, fields.name, fields.lc_error_code]) {
      if (typeof key === "string") reason ??= providerReasons.get(key);
    }
    if (typeof fields.name === "string" && exceptionKinds.has(fields.name) && name === "unknown") name = fields.name;
    network ||= fields.name === "APIConnectionError" || fields.name === "FetchError" || fields.message === "fetch failed";
    knownMessage ??= messageReason(fields.message);
    // OpenRouter nests upstream errors inside metadata.raw. Evaluate only
    // known signals and never forward the raw value to diagnostics.
    if (fields.metadata && typeof fields.metadata === "object") {
      const raw = (fields.metadata as Record<string, unknown>).raw;
      if (typeof raw === "string") {
        try { pending.push(JSON.parse(raw)); } catch { knownMessage ??= messageReason(raw); }
      } else if (raw && typeof raw === "object") pending.push(raw);
    }
    pending.push(fields.error, fields.cause);
  }
  return { status, reason: reason ?? knownMessage, name, network };
}

export function errorCode(error: unknown): string {
  if (error instanceof AgentFailure) return error.code;
  const { status, reason, network } = errorInfo(error);
  if (reason) return reason;
  if (status === 401 || status === 403) return "ai.authentication_failed";
  if (status === 408) return "ai.agent_timeout";
  if (status === 429) return "ai.rate_limited";
  if (status !== undefined && status >= 500) return "ai.provider_unavailable";
  if (status !== undefined && status >= 400) return "ai.request_rejected";
  if (network) return "ai.network_failed";
  return "ai.agent_runtime_interrupted";
}

export type OutputPolicy = {
  limit?: number;
  source: "request" | "provider_default" | "protocol_default" | "summary";
  reason?: "length" | "missing_end" | "incomplete" | "content_filter" | "interrupted" | "completed";
  recovery?: "continue_text" | "rebuild_tool" | "retry_step";
};

// Retry, summary and main model diagnostics must keep the same branch attribution.
export const branchDiagnostics = new AsyncLocalStorage<string>();

export async function diagnostic(emit: Emit, stage: string, outcome: string, step = 0,
  started = performance.now(), error?: unknown, details?: { output_policy?: OutputPolicy; input_tokens?: number; output_tokens?: number; tool_name?: string; queue_ms?: number; parent_call_id?: string }) {
  const info = errorInfo(error);
  const kind = error instanceof AgentFailure && info.name === "unknown" ? "AgentFailure" : info.name;
  await emit({ type: "diagnostic", stage, outcome, step, parent_call_id: branchDiagnostics.getStore(), ...details, elapsed_ms: Math.max(0, Math.round(performance.now() - started)),
    error_code: error ? errorCode(error) : null, exception_kind: error ? kind : "none", http_status: info.status ?? null });
}

export async function writeFrame(frame: Record<string, unknown>, write: (line: string) => Promise<void>) {
  const payload = JSON.stringify(frame) + "\n";
  const size = Buffer.byteLength(payload);
  if (frame.type === "modelTrace" && size >= TRACE_CHUNK_THRESHOLD) {
    // Split large traces to avoid a second full-sized JSON envelope.
    let part = 0;
    for (let offset = 0; offset < payload.length; part++) {
      let end = Math.min(offset + 2 * 1024 * 1024, payload.length);
      if (end < payload.length && /[\uD800-\uDBFF]/.test(payload[end - 1]!)) end--;
      await write(JSON.stringify({ type: "modelTracePart", part, last: end === payload.length, text: payload.slice(offset, end) }) + "\n");
      offset = end;
    }
    return;
  }
  await write(payload);
}

// Parse bytes before decoding so split UTF-8 characters remain intact.
export class FrameReader {
  private chunks: Buffer[] = [];
  private size = 0;
  feed(chunk: Buffer, accept: (value: unknown) => void) {
    let start = 0;
    while (start < chunk.length) {
      const newline = chunk.indexOf(10, start);
      const end = newline < 0 ? chunk.length : newline;
      this.size += end - start;
      if (end > start) this.chunks.push(chunk.subarray(start, end));
      if (newline < 0) return;
      const data = Buffer.concat(this.chunks, this.size);
      this.chunks = [];
      this.size = 0;
      accept(JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(data)));
      start = end + 1;
    }
  }
}

export class RunControl {
  private paused = false;
  private resume?: () => void;
  private pauseTransition?: Promise<void>;
  private readonly pending = new Map<string, { type: "questionRequest" | "mcpRequest" | "sandboxRequest"; resolve: (value: Reply) => void }>();
  private readonly expired = new Map<string, "questionRequest" | "mcpRequest" | "sandboxRequest">();
  private readonly storageRequests = new Map<string, (value: z.infer<typeof storageReply>) => void>();
  // Subscribed branch observers can coexist with ordinary checkpoint operations.
  // Backpressure the producers instead of exceeding the existing 64 RPC budget.
  private readonly storageWaiters = new Set<() => void>();
  readonly abort = new AbortController();
  private readWidth = runtimeDefaults.MAX_PARALLEL_READS;
  private projectCommandTimeoutMs = runtimeDefaults.PROJECT_COMMAND_TIMEOUT_S * 1000;
  private questionReplyMs: number | undefined;
  constructor(readonly emit: Emit) {}
  configureReads(parameters: Configuration["runtimeParameters"]) {
    const { min, max } = parameterCatalog.MAX_PARALLEL_READS;
    const width = parameters.MAX_PARALLEL_READS;
    if (!Number.isInteger(width) || width < min || width > max || this.pending.size || this.expired.size) {
      throw new AgentFailure("ai.agent_invalid_request");
    }
    this.readWidth = width;
  }
  configureProjectCommandTimeout(parameters: Configuration["runtimeParameters"]) {
    this.projectCommandTimeoutMs = parameters.PROJECT_COMMAND_TIMEOUT_S * 1000;
  }
  configureQuestions(config: Configuration) {
    const explicit = config.runtimeParameters.QUESTION_TIMEOUT_S * 1000;
    const deadline = explicit || (config.scheduledRun ? UNATTENDED_QUESTION_MS : 0);
    this.questionReplyMs = deadline ? deadline + 10_000 : undefined;
  }
  stop(reason: unknown) {
    this.abort.abort(reason);
    this.resume?.();
  }
  receive(raw: unknown) {
    const frame = controlFrame.parse(raw);
    if ("paused" in frame) {
      this.paused = frame.paused;
      if (!frame.paused) this.resume?.();
      return;
    }
    if ("storageResult" in frame) {
      const accept = this.storageRequests.get(frame.storageResult.id);
      if (!accept) throw new AgentFailure("ai.agent_protocol_error");
      accept(frame.storageResult);
      return;
    }
    const [type, result] = "questionResult" in frame ? ["questionRequest", frame.questionResult] as const
      : "sandboxResult" in frame ? ["sandboxRequest", frame.sandboxResult] as const : ["mcpRequest", frame.mcpResult] as const;
    const pending = this.pending.get(result.id);
    if (!pending && this.expired.get(result.id) === type) {
      this.expired.delete(result.id);
      return;
    }
    if (!pending || pending.type !== type) {
      throw new AgentFailure("ai.agent_protocol_error");
    }
    this.pending.delete(result.id);
    pending.resolve(Buffer.byteLength(result.output) > RESULT_LIMIT
      ? { id: result.id, output: "ai.agent_tool_result_too_large: Narrow the request or read a smaller range.", isError: true }
      : result);
  }
  async storage(request: Record<string, unknown>, timeoutMs?: number) {
    return this.hostValue(id => ({ type: "storage", id, request }), timeoutMs);
  }

  async oauthAccess(key: string) {
    const access = await this.hostValue(id => ({ type: "oauthAccess", id, key }), 30000);
    if (typeof access !== "string" || !access || /[\r\n]/.test(access)) throw new AgentFailure("ai.agent_protocol_error");
    return access;
  }

  async inputChunk(key: string, offset: number) {
    const chunk = await this.hostValue(id => ({ type: "inputChunk", id, key, offset }));
    if (typeof chunk !== "string" || !chunk.length || chunk.length > 1024 * 1024 || !/^[A-Za-z0-9+/]+={0,2}$/u.test(chunk)) {
      throw new AgentFailure("ai.agent_protocol_error");
    }
    return chunk;
  }

  async saveImage(id: string, data: string) {
    const saved = await this.hostValue(requestId => ({ type: "generatedImage", id, data, requestId }));
    if (saved !== true) throw new AgentFailure("ai.agent_protocol_error");
  }

  private async hostValue(frame: (id: string) => Record<string, unknown>, timeoutMs = 300_000) {
    this.abort.signal.throwIfAborted();
    while (this.storageRequests.size >= 64) {
      const wake = Promise.withResolvers<void>();
      this.storageWaiters.add(wake.resolve);
      const resume = () => wake.resolve();
      this.abort.signal.addEventListener("abort", resume, {once:true});
      try { await wake.promise; }
      finally {
        this.storageWaiters.delete(wake.resolve);
        this.abort.signal.removeEventListener("abort", resume);
      }
      this.abort.signal.throwIfAborted();
    }
    const id = randomUUID();
    const { promise, resolve, reject } = Promise.withResolvers<z.infer<typeof storageReply>>();
    this.storageRequests.set(id, resolve);
    const cancel = () => reject(this.abort.signal.reason);
    this.abort.signal.addEventListener("abort", cancel, { once: true });
    const timer = setTimeout(() => reject(new AgentFailure("ai.agent_checkpoint_timeout")), timeoutMs);
    try {
      const [, result] = await Promise.all([this.emit(frame(id)), promise]);
      if ("error" in result) throw new AgentFailure(result.error);
      return result.value;
    } finally {
      clearTimeout(timer);
      this.storageRequests.delete(id);
      const next = this.storageWaiters.values().next().value;
      if (next) {
        this.storageWaiters.delete(next);
        next();
      }
      this.abort.signal.removeEventListener("abort", cancel);
    }
  }
  async boundary() {
    this.abort.signal.throwIfAborted();
    while (this.paused) {
      this.pauseTransition ??= this.waitForResume();
      await this.pauseTransition;
      this.abort.signal.throwIfAborted();
    }
  }
  private async waitForResume() {
    const resume = Promise.withResolvers<void>();
    this.resume = resume.resolve;
    try {
      await this.emit({ type: "state", paused: true });
      await resume.promise;
      this.abort.signal.throwIfAborted();
      if (!this.paused) await this.emit({ type: "state", paused: false });
    } finally {
      this.resume = undefined;
      this.pauseTransition = undefined;
    }
  }
  async callMcp(name: string, args: Record<string, unknown>, callId: string) {
    return this.hostRequest("mcpRequest", name, args, callId);
  }
  async callSandbox(name: string, callId: string, args: Record<string, unknown>) {
    return this.hostRequest("sandboxRequest", name, args, callId);
  }
  async askQuestions(questions: unknown[], callId: string) {
    return this.hostRequest("questionRequest", "ask_user_question", { questions }, callId);
  }
  private async hostRequest(type: "mcpRequest" | "sandboxRequest" | "questionRequest", name: string, args: Record<string, unknown>, callId: string) {
    // Each graph has one shared broker. A late acknowledgement still owns its
    // place. Other operations retain the two-request protocol budget.
    const capacity = type === "sandboxRequest" ? this.readWidth : 2;
    if (this.pending.size + this.expired.size >= capacity) {
      throw new AgentFailure(this.expired.size ? "ai.agent_tool_busy" : "ai.agent_protocol_error");
    }
    const id = randomUUID();
    const { promise, resolve, reject } = Promise.withResolvers<Reply>();
    const signal = this.abort.signal;
    signal.throwIfAborted();
    this.pending.set(id, { type, resolve });
    const cancel = () => reject(signal.reason);
    signal.addEventListener("abort", cancel, { once: true });
    const command = type === "sandboxRequest" && ["execute", "run_script", "project_edit"].includes(name);
    const requestedMs = typeof args.timeoutMs === "number" && Number.isInteger(args.timeoutMs)
      && args.timeoutMs > 0 && args.timeoutMs <= COMMAND_TIMEOUT_MAX_MS ? args.timeoutMs : 360_000;
    const commandReplyMs = requestedMs + commandReturnGraceMs
      + (args.operation === "runWindows" ? commandApprovalGraceMs : 0);
    const sshRun = type === "sandboxRequest" && name === "ssh_bash" && args.operation === "run";
    const sshTimeoutMs = typeof args.timeoutMs === "number" && Number.isInteger(args.timeoutMs)
      && args.timeoutMs > 0 && args.timeoutMs <= COMMAND_TIMEOUT_MAX_MS
      ? args.timeoutMs : this.projectCommandTimeoutMs;
    const sshReplyMs = (args.background === true ? 0 : sshTimeoutMs)
      + commandReturnGraceMs + commandApprovalGraceMs;
    const replyMs = type === "questionRequest" ? this.questionReplyMs : name === "manage_mcp" ? MCP_MANAGEMENT_REPLY_MS
      : type === "mcpRequest" || name === "skills" || name === "lookup_mcp" || name === "knowledge_search" ? undefined
      : sshRun ? sshReplyMs
      : name === "project_git" ? PROJECT_GIT_REPLY_MS : command ? commandReplyMs : name === "search_web" ? 123_000 : 22000;
    const timer = replyMs === undefined ? undefined : setTimeout(() => {
      // The host may still be finishing the operation. Keep a bounded identity
      // for its late reply and require outcome verification before a redispatch.
      this.pending.delete(id);
      this.expired.set(id, type);
      reject(new AgentFailure("ai.agent_operation_uncertain"));
    }, replyMs);
    try {
      const [, result] = await Promise.all([this.emit(type === "questionRequest" ? { type, id, callId, questions: args.questions } : { type, id, callId, name, arguments: args }), promise]);
      return result;
    } finally {
      clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
      this.pending.delete(id);
    }
  }
}
