import { randomUUID } from "node:crypto";
import { z } from "zod";

export const FRAME_LIMIT = 64 * 1024 * 1024;
export const RESULT_LIMIT = 10 * 1024 * 1024;
export const TOOL_RETRY = "Tool result exceeds the available size budget. Narrow the query, request fewer fields or use pagination, then retry. Do not repeat the same arguments. Do not replay operations with side effects; explain the limitation if a safe retry is unavailable.";

const contentBlock = z.discriminatedUnion("type", [
  z.object({ type: z.literal("text"), text: z.string() }),
  z.object({ type: z.literal("image_url"), image_url: z.object({ url: z.string() }) }),
]);
const mcpTools = z.array(z.strictObject({
    name: z.string().regex(/^mcp__[A-Za-z0-9_-]{1,59}$/),
    description: z.string(),
    inputSchema: z.record(z.string(), z.unknown()),
  })).max(31).default([]);
const projectContext = z.strictObject({ context: z.string().max(17000), timezone: z.string().max(64).nullable(),
  writable: z.boolean().optional() });
export const projectPreparation = projectContext.extend({ mcpTools });
export type ProjectPreparation = z.infer<typeof projectPreparation>;
export const configuration = z.strictObject({
  project: projectContext.extend({ tempDirectory: z.string().min(1).max(32768) }).nullish(),
  model: z.string().min(1), baseUrl: z.url(), apiKey: z.string(),
  format: z.enum(["chatCompletions", "responses", "anthropicMessages"]),
  parameters: z.record(z.string(), z.unknown()),
  session: z.strictObject({ thread: z.uuid(), resume: z.boolean() }).optional(),
  traceContents: z.boolean().optional(),
  contextLimit: z.int().positive(),
  messages: z.array(z.object({
    role: z.enum(["user", "assistant", "system"]),
    content: z.union([z.string(), z.array(contentBlock)]),
  })).min(1),
  mcpTools,
});
export type Configuration = z.infer<typeof configuration>;
export type Emit = (frame: Record<string, unknown>) => Promise<void>;

const reply = z.strictObject({ id: z.string(), output: z.string(), isError: z.boolean() });
const controlFrame = z.union([z.strictObject({ storageResult: z.strictObject({ id: z.uuid(), value: z.unknown() }) }), z.strictObject({ paused: z.boolean() }), z.strictObject({ mcpResult: reply }), z.strictObject({ sandboxResult: reply })]);
type Reply = z.infer<typeof reply>;

export class AgentFailure extends Error {
  constructor(readonly code: string) { super(code); }
}

export function errorCode(error: unknown): string {
  if (error instanceof AgentFailure) return error.code;
  const { status, code, name } = errorInfo(error);
  if (status === 401 || status === 403) return "ai.authentication_failed";
  if (status === 429) return "ai.rate_limited";
  if (status !== undefined && status >= 500) return "ai.provider_unavailable";
  if (code === "context_length_exceeded" || code === "context_window_exceeded") return "ai.context_length_exceeded";
  if (name === "GraphRecursionError") return "ai.agent_step_limit";
  if (name === "TimeoutError" || name === "APIConnectionTimeoutError") return "ai.agent_timeout";
  if (name === "APIConnectionError" || name === "FetchError") return "ai.network_failed";
  if (status !== undefined && status >= 400) return "ai.request_rejected";
  return "ai.agent_generation_failed";
}

function errorInfo(value: unknown) {
  const error = value && typeof value === "object" ? value : {};
  return {
    status: "status" in error && typeof error.status === "number" && Number.isInteger(error.status)
      && error.status >= 100 && error.status < 600 ? error.status : undefined,
    name: error instanceof Error ? error.name : "unknown",
    code: "code" in error && typeof error.code === "string" ? error.code : undefined,
  };
}

export async function diagnostic(emit: Emit, stage: string, outcome: string, step = 0,
  started = performance.now(), error?: unknown, details?: { input_tokens?: number; output_tokens?: number; tool_name?: string }) {
  const info = errorInfo(error);
  const kinds = ["TimeoutError", "APIConnectionError", "BadRequestError", "AuthenticationError",
    "PermissionDeniedError", "RateLimitError", "InternalServerError", "TypeError", "GraphRecursionError"];
  const kind = error instanceof AgentFailure ? "AgentFailure" : kinds.includes(info.name) ? info.name : "unknown";
  await emit({ type: "diagnostic", stage, outcome, step, ...details, elapsed_ms: Math.max(0, Math.round(performance.now() - started)),
    error_code: error ? errorCode(error) : null, exception_kind: error ? kind : "none", http_status: info.status ?? null });
}

// Parse bytes before decoding so split UTF-8 characters and missing line terminators have a hard bound.
export class FrameReader {
  private chunks: Buffer[] = [];
  private size = 0;
  feed(chunk: Buffer, accept: (value: unknown) => void) {
    let start = 0;
    while (start < chunk.length) {
      const newline = chunk.indexOf(10, start);
      const end = newline < 0 ? chunk.length : newline;
      this.size += end - start;
      if (this.size >= FRAME_LIMIT) throw new AgentFailure("ai.agent_protocol_error");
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
  private wake?: () => void;
  private pending?: { id: string; resolve: (value: Reply) => void };
  private readonly storageRequests = new Map<string, (value: unknown) => void>();
  readonly abort = new AbortController();
  constructor(readonly emit: Emit) {}
  stop(reason: unknown) {
    this.abort.abort(reason);
    this.wake?.();
  }
  receive(raw: unknown) {
    const frame = controlFrame.parse(raw);
    if ("paused" in frame) {
      this.paused = frame.paused;
      if (!frame.paused) this.wake?.();
      return;
    }
    if ("storageResult" in frame) {
      const accept = this.storageRequests.get(frame.storageResult.id);
      if (!accept) throw new AgentFailure("ai.agent_protocol_error");
      accept(frame.storageResult.value);
      return;
    }
    const result = "sandboxResult" in frame ? frame.sandboxResult : frame.mcpResult;
    if (!this.pending || this.pending.id !== result.id || Buffer.byteLength(result.output) > RESULT_LIMIT) {
      throw new AgentFailure("ai.agent_protocol_error");
    }
    this.pending.resolve(result);
    this.pending = undefined;
  }
  async storage(request: Record<string, unknown>) {
    this.abort.signal.throwIfAborted();
    if (this.storageRequests.size >= 64) throw new AgentFailure("ai.agent_protocol_error");
    const id = randomUUID();
    const { promise, resolve, reject } = Promise.withResolvers<unknown>();
    this.storageRequests.set(id, resolve);
    const cancel = () => reject(this.abort.signal.reason);
    this.abort.signal.addEventListener("abort", cancel, { once: true });
    const timer = setTimeout(() => reject(new AgentFailure("ai.agent_timeout")), 15000);
    try {
      const [, result] = await Promise.all([this.emit({ type: "storage", id, request }), promise]);
      return result;
    } finally {
      clearTimeout(timer);
      this.storageRequests.delete(id);
      this.abort.signal.removeEventListener("abort", cancel);
    }
  }
  async boundary() {
    this.abort.signal.throwIfAborted();
    if (!this.paused) return;
    await this.emit({ type: "state", paused: true });
    while (this.paused && !this.abort.signal.aborted) {
      await new Promise<void>(resolve => { this.wake = resolve; });
    }
    this.wake = undefined;
    this.abort.signal.throwIfAborted();
    await this.emit({ type: "state", paused: false });
  }
  async callMcp(name: string, args: Record<string, unknown>, callId: string) {
    return this.hostRequest("mcpRequest", name, args, callId);
  }
  async callSandbox(name: string, callId: string, args: Record<string, unknown>) {
    return this.hostRequest("sandboxRequest", name, args, callId);
  }
  private async hostRequest(type: "mcpRequest" | "sandboxRequest", name: string, args: Record<string, unknown>, callId: string) {
    if (this.pending) throw new AgentFailure("ai.agent_protocol_error");
    const id = randomUUID();
    const { promise, resolve, reject } = Promise.withResolvers<Reply>();
    const signal = this.abort.signal;
    signal.throwIfAborted();
    this.pending = { id, resolve };
    const cancel = () => reject(signal.reason);
    signal.addEventListener("abort", cancel, { once: true });
    const timer = setTimeout(() => reject(new AgentFailure("ai.agent_timeout")), type === "sandboxRequest" ? 22000 : 9500);
    try {
      const [, result] = await Promise.all([this.emit({ type, id, callId, name, arguments: args }), promise]);
      return result;
    } finally {
      clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
      this.pending = undefined;
    }
  }
}
