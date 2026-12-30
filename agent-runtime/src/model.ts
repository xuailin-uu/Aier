import { teamSourceProof } from "./team-receipt.js";
import { completionReason } from "./output-recovery.js";
import { googleBody, googleStream } from "./antigravity.js";
import { textCost } from "./context-usage.js";
import { attachRequestData } from "./input-files.js";
import type { Agent as HttpAgent } from "undici";
import { ChatOpenAICompletions, ChatOpenAIResponses, type OpenAIClient } from "@langchain/openai";
import { ChatAnthropic } from "@langchain/anthropic";
import { BaseCallbackHandler, type HandleLLMNewTokenCallbackFields, type NewTokenIndices } from "@langchain/core/callbacks/base";
import type { BaseChatModel } from "@langchain/core/language_models/chat_models";
import { AIMessage, AIMessageChunk } from "@langchain/core/messages";
import { AgentFailure, branchDiagnostics, errorCode, isControlFailure, type Configuration, type OutputPolicy, type RunControl } from "./protocol.js";

// Only source metadata belongs in a receipt. Anthropic result blocks also contain encrypted page data.
function sourceRows(value: unknown) {
  if (!Array.isArray(value)) return value;
  return value.slice(0, 32).map(row => Object.fromEntries(
    ["type", "url", "title", "snippet", "page_age"].flatMap(key =>
      typeof row?.[key] === "string" ? [[key, row[key].slice(0, 2048)]] : []),
  ));
}

// Only sanitize diagnostic copies. The provider needs the original reasoning
// on later tool turns, and context accounting must see the actual wire body.
function sanitizeTrace(value: unknown): unknown {
  if (typeof value === "string" && /^data:image\/[^,]+;base64,/i.test(value)) return "[image omitted]";
  if (typeof value === "string" && /^data:application\/pdf;base64,/i.test(value)) return "[file omitted]";
  if (Array.isArray(value)) return value.map(sanitizeTrace);
  if (!value || typeof value !== "object") return value;
  const block = value as Record<string, unknown>;
  if (block.type === "base64" && String(block.media_type).startsWith("image/")) {
    return { ...block, data: "[image omitted]" };
  }
  if (block.type === "function_call_output" && typeof block.output === "string"
      && block.output.startsWith("[{") && block.output.includes('"mimeType":"application/pdf"') && block.output.includes('"data":"')) {
    return { ...block, output: "[file omitted]" };
  }
  if (block.type === "base64" && block.media_type === "application/pdf") {
    return { ...block, data: "[file omitted]" };
  }
  return Object.fromEntries(Object.entries(block)
    .filter(([key]) => !["reasoning_content", "reasoning_details", "thoughtSignature", "inlineData", "encrypted_content"].includes(key))
    .map(([key, item]) => [key, sanitizeTrace(item)]));
}

type TerminalEvent = Extract<OpenAIClient.Responses.ResponseStreamEvent, {
  type: "response.incomplete" | "response.completed" | "response.failed";
}>;

function unfinishedItem(item: OpenAIClient.Responses.ResponseOutputItem) {
  return (item.type === "message" || item.type === "function_call") &&
    item.status != null && item.status !== "completed";
}

function responseTerminal(event: TerminalEvent, unfinished: boolean) {
  const { status, incomplete_details, output } = event.response;
  const reason = incomplete_details?.reason;
  const items = Array.isArray(output) ? output : [];
  const messages = items.filter(item => item?.type === "message");
  return {
    event: event.type,
    status: status === "completed" || status === "incomplete" || status === "failed" ? status : status == null ? "missing" : "other",
    reason: reason === "max_output_tokens" || reason === "content_filter" ? reason : reason == null ? "missing" : "other",
    messages: messages.length,
    multiline: messages.some(message => Array.isArray(message.content) && message.content.some(
      part => part?.type === "output_text" && typeof part.text === "string" && /[\r\n]/.test(part.text))),
    incompleteItem: unfinished || items.some(item => item && unfinishedItem(item)),
  };
}

type AttemptUsage = { input_tokens?: number; output_tokens?: number };

type CacheDetails = {
  cached_tokens?: unknown;
  cache_write_tokens?: unknown;
  cache_write_tokens_details?: { ttl_30m_tokens?: unknown; ttl_12h_tokens?: unknown };
};

type StreamUsage = {
  input_tokens?: unknown;
  output_tokens?: unknown;
  prompt_tokens?: unknown;
  completion_tokens?: unknown;
  prompt_tokens_details?: CacheDetails | null;
  input_tokens_details?: CacheDetails | null;
  prompt_cache_hit_tokens?: unknown;
  cache_read_input_tokens?: unknown;
  cache_creation_input_tokens?: unknown;
  cache_creation?: { ephemeral_5m_input_tokens?: unknown; ephemeral_1h_input_tokens?: unknown } | null;
};

function validCount(n: unknown): n is number {
  return typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
}

function cacheWriteSum(short: unknown, long: unknown) {
  if (!validCount(short)) return validCount(long) ? long : undefined;
  return validCount(long) ? short + long : short;
}

export class ModelStream extends BaseCallbackHandler {
  name = "desktop_model_stream";
  private providerBytes = 0;
  private allowTeamRead = false;
  private decodingSse = false;
  private call?: {
    started: number;
    startedAtMs: number;
    teamSourceProof?: string;
    readReported?: boolean;
    status?: number;
    firstTokenMs?: number;
    firstReasoningMs?: number;
    firstToolNameMs?: number;
    firstToolArgsMs?: number;
    terminal?: ReturnType<typeof responseTerminal>;
  };
  private sshPreparation: "pending" | "active" | undefined;

  // Save only the latest reported counters. A later partial snapshot must not
  // erase earlier fields, and explicit zero is distinct from absent usage.
  private usage: { input?: number; output?: number; cacheRead?: number; cacheCreation?: number } = {};
  recordUsage(input: unknown, output: unknown, cacheRead: unknown, cacheCreation: unknown) {
    const usage = this.usage;
    if (validCount(input)) usage.input = input;
    if (validCount(output)) usage.output = output;
    if (validCount(cacheRead)) usage.cacheRead = cacheRead;
    if (validCount(cacheCreation)) usage.cacheCreation = cacheCreation;
  }

  recordStreamUsage(usage: StreamUsage) {
    const details = usage.prompt_tokens_details ?? usage.input_tokens_details;
    const writes = details?.cache_write_tokens_details;
    const creation = usage.cache_creation;
    this.recordUsage(
      usage.prompt_tokens ?? usage.input_tokens,
      usage.completion_tokens ?? usage.output_tokens,
      usage.cache_read_input_tokens ?? details?.cached_tokens ?? usage.prompt_cache_hit_tokens,
      usage.cache_creation_input_tokens ?? details?.cache_write_tokens
        ?? cacheWriteSum(creation?.ephemeral_5m_input_tokens, creation?.ephemeral_1h_input_tokens)
        ?? cacheWriteSum(writes?.ttl_30m_tokens, writes?.ttl_12h_tokens),
    );
  }

  // Keep provider units in the HTTP log. The context counter includes
  // Anthropic cache reads and writes, matching LangChain's input units.
  contextCounters(format: Configuration["format"]): AttemptUsage {
    const { input, output, cacheRead, cacheCreation } = this.usage;
    return { input_tokens: input !== undefined && format === "anthropicMessages"
      ? input + (cacheRead ?? 0) + (cacheCreation ?? 0) : input, output_tokens: output };
  }

  // The SDK is configured with maxRetries: 0. Every desktop retry opens a new attempt.
  async observeCall<T extends AIMessage>(config: Configuration, summary: boolean, invoke: () => T | Promise<T>,
    account: (usage: AttemptUsage) => void) {
    this.decodingSse = false;
    this.allowTeamRead = config.teamRead === true && this.visible && !summary && !branchDiagnostics.getStore();
    this.usage = {};
    if (this.visible && !summary && config.remoteProject) this.sshPreparation = "pending";
    const before = this.receivedBytes;
    let response: T | undefined;
    let failure: string | undefined;
    try {
      response = await invoke();
      // Some streaming adapters return an incomplete message on abort.
      if (this.requestSignal?.aborted) failure = errorCode(this.requestAbortReason);
      return response;
    } catch (error) {
      if (error instanceof SyntaxError && (this.decodingSse || this.receivedBytes > before) && !this.requestSignal?.aborted) {
        failure = "ai.agent_missing_end";
        throw new AgentFailure(failure, undefined, { cause: error });
      }
      failure = errorCode(this.requestAbortReason ?? error);
      if (failure === "ai.agent_runtime_interrupted" && this.decodingSse && !this.requestSignal?.aborted) {
        failure = "ai.agent_model_interrupted";
        throw new AgentFailure(failure, undefined, { cause: error });
      }
      throw error;
    } finally {
      const call = this.call;
      this.call = undefined;
      this.allowTeamRead = false;
      // The SDK can throw before returning the assembled message. Account once
      // at the attempt boundary, even for cancelled or incomplete streams.
      // A non-streaming SDK result can contain real usage without a chunk.
      // Streaming converters can synthesize zeroes or estimatedTokenUsage.
      const sdk = response?.usage_metadata;
      if (sdk && !this.decodingSse && !response?.response_metadata.estimatedTokenUsage && !Object.keys(this.usage).length) {
        const details = sdk.input_token_details;
        const input = config.format === "anthropicMessages"
          ? sdk.input_tokens - (details?.cache_read ?? 0) - (details?.cache_creation ?? 0) : sdk.input_tokens;
        this.recordUsage(input, sdk.output_tokens, details?.cache_read, details?.cache_creation);
      }
      account(this.contextCounters(config.format));
      const { input, output, cacheRead, cacheCreation } = this.usage;
      const durationMs = call && Math.round(performance.now() - call.started);
      const preparing = this.sshPreparation === "active";
      this.sshPreparation = undefined;
      if (preparing) await this.control.emit({ type: "sshPreparation", active: false });
      if (call) {
        await this.control.emit({ type: "modelCall", report: {
          slot: config.callSlot, summary, startedAtMs: call.startedAtMs, parentCallId: branchDiagnostics.getStore(), teamSourceProof: summary ? undefined : call.teamSourceProof, status: call.status, firstTokenMs: call.firstTokenMs, terminal: call.terminal,
          step: this.step, durationMs, firstReasoningMs: call.firstReasoningMs,
          firstToolNameMs: call.firstToolNameMs, firstToolArgsMs: call.firstToolArgsMs,
          reason: response ? completionReason(response, config.format) : undefined,
          error: failure, input, output, cacheCreation, cacheRead,
        } });
      }
    }
  }

  async dispatch(url: string, request: RequestInit, tracked: boolean, proof?: string) {
    const call = tracked ? this.call = { started: performance.now(), startedAtMs: Date.now(), ...(proof && { teamSourceProof: proof }) } : undefined;
    const response = await fetch(url, request);
    this.decodingSse = response.ok && /^text\/event-stream\b/i.test(response.headers.get("content-type") ?? "");
    if (call && this.call === call) this.call.status = response.status;
    return response;
  }

  beginAttempt(step: number) {
    this.step = step;
    // Retry and side-effect guards compare lifetime counts across attempts.
    if (!this.visible) this.textBytes = 0;
  }
  private readonly imageIds = new Set<string>();
  private readonly rejectedImages = new Set<string>();
  imageFailure?: AgentFailure;
  nonReplayableRequests = 0;
  sawToolFragment = false;
  // Set by the Responses adapter for the actual request, including forced tool choices.
  guardDispatch = false;
  get imageCount() { return this.imageIds.size; }
  get receivedBytes(): number { return this.providerBytes; }
  onStreamProgress?: () => void;
  onText?: (text: string) => void;
  requestSignal: AbortSignal | undefined;
  // Keep AbortError on the transport: OpenAI flushes usage on a normal abort,
  // but throws away buffered chunks if interrupted with a custom error.
  get requestAbortReason(): unknown {
    const reason = this.requestSignal?.reason;
    return reason instanceof DOMException && reason.name === "AbortError" ? new AgentFailure("ai.cancelled") : reason;
  }
  measureContext?: (body: Record<string, unknown>) => Promise<void>;
  onUsageChunk?: () => Promise<void>;
  retryAfter: string | null = null;
  textBytes = 0;
  step = 0;
  suppressText = false;
  suppressHostedWrites = false;
  suppressHostedTools = false;
  continueFromLocalHistory = false;
  private lastTextStep = 0;
  constructor(private readonly control: RunControl, readonly dispatcher: HttpAgent, readonly traceContents = false, readonly visible = true) {
    super({ _awaitHandler: true, raiseError: true });
  }
  oauthAccess(key: string) { return this.control.oauthAccess(key); }
  attachmentBody(body: string) {
    return attachRequestData(body, this.control);
  }
  async restoreVisibleText(text: string) {
    if (!this.visible) return;
    this.textBytes = Buffer.byteLength(text);
    this.lastTextStep = text ? this.step : 0;
    await this.control.emit({ type: "textSnapshot", text });
  }
  async trace(field: "inputs" | "outputs", content: unknown) {
    if (this.traceContents) await this.control.emit({ type: "modelTrace", step: this.step, field, content: sanitizeTrace(content) });
  }
  async providerActivity(id: unknown, name: "web_search" | "code_interpreter" | "image_generation", status: "running" | "completed" | "failed" | "interrupted",
    search?: { input?: unknown; results?: unknown; inputDelta?: string }) {
    if (this.visible && typeof id === "string" && id.length > 0 && id.length <= 128) {
      this.onStreamProgress?.();
      await this.control.emit({ type: "providerActivity", id, name, status, search });
    }
  }

  recordTerminal(event: TerminalEvent, unfinished: boolean) {
    const terminal = responseTerminal(event, unfinished);
    if (this.call) this.call.terminal = terminal;
    return terminal;
  }

  async observeResponse(event: OpenAIClient.Responses.ResponseStreamEvent, imagesEnabled: boolean) {
    if (!this.visible) return;
    if (event.type === "response.image_generation_call.in_progress" || event.type === "response.image_generation_call.generating") {
      if (!imagesEnabled) throw new AgentFailure("ai.agent_tool_not_allowed");
      await this.providerActivity(event.item_id, "image_generation", "running");
    } else if (event.type === "response.web_search_call.in_progress" || event.type === "response.web_search_call.searching"
      || event.type === "response.web_search_call.completed") {
      await this.providerActivity(event.item_id, "web_search", event.type.endsWith(".completed") ? "completed" : "running");
    } else {
      const items = event.type === "response.output_item.added" || event.type === "response.output_item.done" ? [event.item]
        : event.type === "response.completed" || event.type === "response.incomplete" ? event.response.output ?? [] : [];
      for (const item of items) {
        if (item.type === "image_generation_call") {
          if (!imagesEnabled) throw new AgentFailure("ai.agent_tool_not_allowed");
          // The SDK also puts result into message content and tool_outputs. Keep bytes out of graph checkpoints and traces.
          const data = item.result;
          item.result = null;
          this.providerBytes += 1;
          if (event.type === "response.output_item.added") {
            await this.providerActivity(item.id, "image_generation", "running");
          } else if (!this.imageIds.has(item.id) && !this.rejectedImages.has(item.id)) {
            if (this.imageIds.size + this.rejectedImages.size >= 4) {
              this.imageFailure ??= new AgentFailure("ai.agent_image_unavailable");
              continue;
            }
            // A terminal response can provide the item again. Give it a chance to include the full result.
            if (event.type === "response.output_item.done" && (item.status !== "completed" || !data)) continue;
            try {
              if (item.status !== "completed" || !data || !item.id || item.id.length > 128 ||
                data.length > 4 * Math.ceil(20 * 1024 * 1024 / 3)) {
                throw new AgentFailure("ai.agent_image_unavailable");
              }
              await this.control.saveImage(item.id, data);
              this.imageIds.add(item.id);
              await this.providerActivity(item.id, "image_generation", "completed");
            } catch (error) {
              this.control.abort.signal.throwIfAborted();
              if (isControlFailure(error)) throw error;
              if (item.id && item.id.length <= 128) this.rejectedImages.add(item.id);
              this.imageFailure ??= new AgentFailure("ai.agent_image_unavailable");
              await this.providerActivity(item.id, "image_generation", "failed");
            }
          }
          continue;
        }
        if (item.type !== "web_search_call" && item.type !== "code_interpreter_call") continue;
        const status = item.status === "completed" || item.status === "failed" ? item.status
          : event.type === "response.output_item.added" && item.status !== "incomplete" ? "running" : "interrupted";
        if (item.type === "web_search_call") {
          const { sources, ...input } = item.action?.type === "search" ? item.action : { ...item.action, sources: undefined };
          const results = "results" in item ? item.results : sources;
          await this.providerActivity(item.id, "web_search", status, { input, results: sourceRows(results) });
        } else {
          await this.providerActivity(item.id, "code_interpreter", status);
        }
      }
    }
  }

  async handleLLMNewToken(token: string, _idx: NewTokenIndices, _run: string,
    _parent?: string, _tags?: string[], fields?: HandleLLMNewTokenCallbackFields) {
    this.control.abort.signal.throwIfAborted();
    this.onStreamProgress?.();
    const chunk = fields?.chunk;
    const message = chunk && "message" in chunk ? chunk.message : undefined;
    if (this.onUsageChunk && AIMessageChunk.isInstance(message) && message.usage_metadata) {
      await this.onUsageChunk();
    }
    // The pinned SDK duplicates tool deltas in OpenAI kwargs and Anthropic content blocks.
    const toolChunks = message && AIMessageChunk.isInstance(message) ? message.tool_call_chunks : undefined;
    if (toolChunks?.length) this.sawToolFragment = true;
    const content = toolChunks?.length && Array.isArray(message?.content)
      ? message.content.filter(block => block.type !== "input_json_delta") : message?.content;
    const size = JSON.stringify(message ? [content, message.additional_kwargs,
      Array.isArray(message.additional_kwargs.tool_calls) ? undefined : toolChunks] : token);
    this.providerBytes += Buffer.byteLength(size);
    const text = message ? message.text : token;
    const raw = message?.additional_kwargs.reasoning_content;
    const thought = typeof raw === "string" ? raw : Array.isArray(content)
      ? content.map(part => part.type === "reasoning" && "reasoning" in part && typeof part.reasoning === "string"
        ? part.reasoning : part.type === "thinking" && "thinking" in part && typeof part.thinking === "string" ? part.thinking : "").join("") : "";
    if (this.call && (text || toolChunks?.length || thought)) {
      const elapsed = Math.round(performance.now() - this.call.started);
      this.call.firstTokenMs ??= elapsed;
      if (this.allowTeamRead && this.call.teamSourceProof && !this.call.readReported
          && this.call.status !== undefined && this.call.status >= 200 && this.call.status < 300
          && !this.requestSignal?.aborted
          && (text.trim() || thought.trim() || toolChunks?.some(part => part.name?.trim() || part.args?.trim()))) {
        this.call.readReported = true;
        await this.control.emit({ type: "teamRead", proof: this.call.teamSourceProof, startedAtMs: this.call.startedAtMs });
      }
      if (thought) this.call.firstReasoningMs ??= elapsed;
      if (toolChunks?.some(part => part.name)) this.call.firstToolNameMs ??= elapsed;
      if (toolChunks?.some(part => part.args)) this.call.firstToolArgsMs ??= elapsed;
    }
    // A tool name may precede its arguments. This hint never creates a receipt or dispatches a command.
    if (this.sshPreparation === "pending" && toolChunks?.some(part => part.name === "ssh_bash")) {
      this.sshPreparation = "active";
      await this.control.emit({ type: "sshPreparation", active: true });
    }
    if (text) this.onText?.(text);
    const delta = text && this.lastTextStep && this.lastTextStep !== this.step ? "\n\n" + text : text;
    if (!this.suppressText) this.textBytes += Buffer.byteLength(delta);
    await this.control.emit({ type: "activity" });
    if (this.visible && !this.suppressText && thought) {
      await this.control.emit({ type: "reasoning", text: thought });
    }
    if (delta && this.visible && !this.suppressText) {
      this.lastTextStep = this.step;
      await this.control.emit({ type: "delta", text: delta });
    }
  }
}

class AgentAnthropicModel extends ChatAnthropic {
  constructor(options: ConstructorParameters<typeof ChatAnthropic>[0], private readonly observer: ModelStream) {
    super(options);
  }

  // LangChain 1.5.13 dereferences message_delta.usage.output_tokens even on
  // compatible gateways that send only the stop reason. Keep the SDK's SSE
  // parser and cancellation controller, and never invent a missing stop reason.
  protected override async createStreamWithRetry(...args: Parameters<ChatAnthropic["createStreamWithRetry"]>) {
    const stream = await super.createStreamWithRetry(...args);
    const events = { [Symbol.asyncIterator]: stream[Symbol.asyncIterator].bind(stream) };
    const observer = this.observer;
    stream[Symbol.asyncIterator] = async function* () {
      let stopped = false;
      for await (const event of events) {
        const usage = event.type === "message_start" ? event.message.usage : event.type === "message_delta" ? event.usage : undefined;
        if (usage) observer.recordStreamUsage(usage);
        if (event.type === "message_delta" && event.delta?.stop_reason) stopped = true;
        if (event.type === "message_delta" && event.delta && !event.usage) {
          // Usage chunks are additive. No reported increment on this frame.
          yield { ...event, usage: { output_tokens: 0 } } as typeof event;
        } else {
          yield event;
        }
        if (event.type === "message_stop") {
          if (stopped) return;
          break;
        }
      }
      throw new AgentFailure("ai.agent_missing_end");
    };
    return stream;
  }

  override async *_streamResponseChunks(...args: Parameters<ChatAnthropic["_streamResponseChunks"]>) {
    let search: { index: unknown; id: string } | undefined;
    for await (const chunk of super._streamResponseChunks(...args)) {
      const message = chunk.message;
      if (AIMessageChunk.isInstance(message) && Array.isArray(message.content)) {
        for (const block of message.content) {
          if (block.type === "server_tool_use" && block.name === "web_search" && typeof block.id === "string") {
            search = { index: block.index, id: block.id };
            await this.observer.providerActivity(search.id, "web_search", "running", { input: block.input });
          } else if (block.type === "input_json_delta" && search && block.index === search.index && typeof block.input === "string") {
            // The pinned adapter also emits these hosted fragments as anonymous local tool calls.
            // Keep the native content for history and exclude only this block from local dispatch.
            message.tool_call_chunks = [];
            message.tool_calls = [];
            message.invalid_tool_calls = [];
            await this.observer.providerActivity(search.id, "web_search", "running", { inputDelta: block.input });
          } else if (block.type === "web_search_tool_result") {
            const result = block.content;
            const failed = result && typeof result === "object" && "type" in result && result.type === "web_search_tool_result_error";
            await this.observer.providerActivity(block.tool_use_id, "web_search", failed ? "failed" : "completed", { results: sourceRows(result) });
            search = undefined;
          }
        }
      }
      yield chunk;
    }
  }
}

const outputsWithoutHostedWrites = new Set(["message", "reasoning", "function_call", "web_search_call"]);
const providerSessionItems = new Set([
  "item_reference", "image_generation_call", "code_interpreter_call", "mcp_call", "computer_call", "shell_call", "local_shell_call",
]);

function canExecuteHostedWrite(tool: OpenAIClient.Responses.Tool) {
  return tool.type === "image_generation" || tool.type === "code_interpreter";
}

type ResponseMessage = Extract<OpenAIClient.Responses.ResponseOutputItem, { type: "message" }>;
type ResponseFunctionCall = Extract<OpenAIClient.Responses.ResponseOutputItem, { type: "function_call" }>;
type ResponseDelta = Extract<OpenAIClient.Responses.ResponseStreamEvent, { type: "response.output_text.delta" }>;

function endsCommentary(item: ResponseMessage) {
  const text = item.content?.length === 1 && item.content[0]?.type === "output_text" ? item.content[0].text : "";
  return item.phase === "commentary" && item.status === "completed" && typeof text === "string"
    && !!text && !/[\r\n]$/.test(text) && !text.includes("```") && !text.includes("~~~");
}

function startsParagraph(item: ResponseMessage) {
  return item.phase === "commentary" || item.phase === "final_answer";
}

// LangChain concatenates text from separate Responses messages.
function responseParagraphs() {
  let lastTextId: string | undefined;
  let afterCommentary = false;
  let separateId: string | undefined;
  return (event: OpenAIClient.Responses.ResponseStreamEvent) => {
    if (event.type === "response.output_item.done" && event.item.type === "message") {
      afterCommentary = event.item.id === lastTextId && endsCommentary(event.item);
    } else if (event.type === "response.output_item.added" && event.item.type === "message") {
      const { id } = event.item;
      separateId = afterCommentary && id !== lastTextId && startsParagraph(event.item) ? id : undefined;
      afterCommentary = false;
    } else if (event.type === "response.output_text.delta" && event.delta) {
      const separate = separateId && separateId === event.item_id;
      lastTextId = event.item_id;
      separateId = undefined;
      if (separate && !event.delta.startsWith("\n") && !event.delta.startsWith("\r")) {
        return { ...event, delta: "\n\n" + event.delta };
      }
    }
    return event;
  };
}

// The pinned adapter consumes only text deltas. Some gateways send the last
// message exclusively in the terminal envelope. Never infer a missing tool.
function* trailingText(event: TerminalEvent, last: ResponseDelta | undefined, paragraphs: boolean): Generator<ResponseDelta> {
  const { status, incomplete_details, output } = event.response;
  if (event.type === "response.failed" || (status !== "completed" && status !== "incomplete")
    || incomplete_details?.reason === "content_filter" || !Array.isArray(output)) return;
  let previous: ResponseMessage | undefined;
  for (const [index, item] of output.entries()) {
    if (item?.type !== "message" || !Array.isArray(item.content)) continue;
    const separate = paragraphs && previous && previous.id !== item.id && endsCommentary(previous) && startsParagraph(item);
    previous = item;
    if (last && index < last.output_index) continue;
    for (const [partIndex, part] of item.content.entries()) {
      if (part?.type !== "output_text" || typeof part.text !== "string" || !part.text) continue;
      let delta = part.text;
      if (last && (index === last.output_index || item.id === last.item_id) && partIndex <= last.content_index) {
        if (partIndex !== last.content_index || item.id !== last.item_id || !part.text.startsWith(last.delta)) continue;
        delta = part.text.slice(last.delta.length);
        if (!delta) continue;
      } else if (separate && partIndex === 0 && !/^[\r\n]/.test(delta)) {
        delta = "\n\n" + delta;
      }
      yield { type: "response.output_text.delta", item_id: item.id, output_index: index, content_index: partIndex,
        delta, logprobs: [], sequence_number: event.sequence_number };
    }
  }
}

// The pinned LangChain chunk converter skips response.failed and error events.
// Inspect terminal events after the SDK decodes SSE and before it converts successful chunks.
class AgentResponsesModel extends ChatOpenAIResponses {
  constructor(options: ConstructorParameters<typeof ChatOpenAIResponses>[0], private readonly streamObserver: ModelStream,
    private readonly hostedTools: OpenAIClient.Responses.Tool[] = []) {
    super(options);
  }

  override invocationParams(options?: Parameters<ChatOpenAIResponses["invocationParams"]>[0] & { desktopMemory?: string }) {
    const params = super.invocationParams(options);
    if (this.streamObserver.continueFromLocalHistory) {
      // A remote outcome may be unknown. Only local receipts are safe to reuse.
      if (typeof params.tool_choice === "object" && params.tool_choice &&
        ["image_generation", "code_interpreter"].includes(params.tool_choice.type)) delete params.tool_choice;
      delete params.previous_response_id;
      delete params.conversation;
    }
    // The pinned Responses adapter drops a string-valued required choice during conversion.
    if (options?.tool_choice === "required") params.tool_choice = "required";
    if (!this.streamObserver.suppressHostedTools && this.hostedTools.length && (!params.tool_choice || params.tool_choice === "auto")) {
      const available = this.hostedTools.filter(tool =>
        (!(this.streamObserver.suppressHostedWrites || this.streamObserver.continueFromLocalHistory)
          || !canExecuteHostedWrite(tool))
        && (!this.streamObserver.imageFailure || tool.type !== "image_generation"));
      params.tools = [...(params.tools ?? []), ...available];
      if (available.some(tool => tool.type === "web_search" || tool.type === "web_search_preview")) {
        params.include = [...new Set([...(params.include ?? []), "web_search_call.action.sources" as const])];
      }
    }
    if (options?.desktopMemory) params.instructions = [params.instructions, options.desktopMemory].filter(Boolean).join("\n\n");
    return params;
  }

  override completionWithRetry(request: OpenAIClient.Responses.ResponseCreateParamsStreaming, options?: OpenAIClient.RequestOptions):
    Promise<AsyncIterable<OpenAIClient.Responses.ResponseStreamEvent>>;
  override completionWithRetry(request: OpenAIClient.Responses.ResponseCreateParamsNonStreaming, options?: OpenAIClient.RequestOptions):
    Promise<OpenAIClient.Responses.Response>;
  override async completionWithRetry(request: OpenAIClient.Responses.ResponseCreateParams, options?: OpenAIClient.RequestOptions):
    Promise<OpenAIClient.Responses.Response | AsyncIterable<OpenAIClient.Responses.ResponseStreamEvent>> {
    if (!request.stream) return super.completionWithRetry(request, options);
    const observer = this.streamObserver;
    if (observer.continueFromLocalHistory && Array.isArray(request.input)) {
      request = { ...request, input: request.input.filter(item => !providerSessionItems.has(item.type ?? "")) };
    }
    const imagesEnabled = request.tools?.some(tool => tool.type === "image_generation") ?? false;
    const statefulRequest = Boolean(request.conversation || request.previous_response_id);
    const hostedWriteEnabled = request.tools?.some(canExecuteHostedWrite) ?? false;
    // A disconnected request may have reached the provider before the first SSE frame.
    observer.guardDispatch = statefulRequest || hostedWriteEnabled;
    let events: AsyncIterable<OpenAIClient.Responses.ResponseStreamEvent>;
    try {
      events = await super.completionWithRetry(request, options);
    } finally {
      observer.guardDispatch = false;
    }
    return (async function* () {
      const format = request.text?.format?.type;
      const paragraphs = observer.visible && !observer.suppressText && (!format || format === "text")
        ? responseParagraphs() : undefined;
      let hostedWriteObserved = false;
      let completedWithoutHostedWrites = false;
      let terminal = false;
      let unfinished = false;
      let lastText: ResponseDelta | undefined;
      // The SDK dispatches the streamed arguments, not the terminal copy.
      // A missing or conflicting stream must be rebuilt before a tool can run.
      const calls = new Map<number, ResponseFunctionCall & { confirmed: boolean }>();
      const confirmCall = (item: ResponseFunctionCall, index: number) => {
        const streamed = calls.get(index);
        if (streamed && streamed.call_id === item.call_id && streamed.name === item.name
          && (!streamed.id || !item.id || streamed.id === item.id) && streamed.arguments === item.arguments) {
          streamed.confirmed = true;
        } else unfinished = true;
      };
      for await (let event of events) {
        const usage = "response" in event && event.response?.usage;
        if (usage) observer.recordStreamUsage(usage);
        if (event.type === "response.output_item.added" && event.item.type === "function_call") {
          observer.sawToolFragment = true;
          unfinished ||= calls.has(event.output_index);
          calls.set(event.output_index, { ...event.item, confirmed: false });
        } else if (event.type === "response.function_call_arguments.delta" || event.type === "response.function_call_arguments.done") {
          observer.sawToolFragment = true;
          const call = calls.get(event.output_index);
          if (!call || (call.id && event.item_id && call.id !== event.item_id)) unfinished = true;
          else if (event.type === "response.function_call_arguments.done") unfinished ||= call.arguments !== event.arguments;
          else if (call.confirmed) unfinished = true;
          else call.arguments += event.delta;
        } else if (event.type === "response.output_item.done") {
          unfinished ||= unfinishedItem(event.item);
          if (event.item.type === "function_call") {
            observer.sawToolFragment = true;
            confirmCall(event.item, event.output_index);
          }
        }
        if (event.type === "response.output_text.delta" && event.delta) {
          lastText = lastText && lastText.item_id === event.item_id && lastText.content_index === event.content_index
            ? { ...event, delta: lastText.delta + event.delta } : event;
        }
        if (event.type === "response.failed" || event.type === "response.completed" || event.type === "response.incomplete") {
          if (Array.isArray(event.response.output)) {
            for (const [index, item] of event.response.output.entries()) {
              if (item?.type !== "function_call") continue;
              observer.sawToolFragment = true;
              confirmCall(item, index);
            }
          }
          // A valid JSON prefix alone cannot authorize a tool. Either the item
          // or the terminal envelope must confirm the same complete call.
          for (const call of calls.values()) unfinished ||= !call.confirmed;
          const original = observer.recordTerminal(event, unfinished);
          // Some gateways disagree about the event, envelope and item status.
          // Keep the original signals for diagnostics and never dispatch an unfinished tool.
          if (event.type !== "response.failed" && (event.type === "response.incomplete"
            || original.incompleteItem || event.response.incomplete_details?.reason)) {
            event = { ...event, response: { ...event.response, status: "incomplete" } };
          }
          yield* trailingText(event, lastText, !!paragraphs);
        }
        if (event.type === "response.failed" || event.type === "error") {
          const reason = errorCode(event.type === "error" ? event : event.response.error);
          throw new AgentFailure(reason === "ai.agent_runtime_interrupted" ? "ai.provider_stream_failed" : reason);
        }
        if (hostedWriteEnabled && !statefulRequest) {
          if (event.type === "response.output_item.added" || event.type === "response.output_item.done") {
            hostedWriteObserved ||= !outputsWithoutHostedWrites.has(event.item.type);
          } else if (event.type.startsWith("response.image_generation_call.")
            || event.type.startsWith("response.code_interpreter_call.")) {
            hostedWriteObserved = true;
          }
          if (event.type === "response.completed") {
            const output = event.response.output;
            completedWithoutHostedWrites = event.response.status === "completed" && Array.isArray(output)
              && output.every(item => outputsWithoutHostedWrites.has(item.type));
          }
        }
        if (event.type === "response.image_generation_call.partial_image") continue;
        await observer.observeResponse(event, imagesEnabled);
        yield paragraphs ? paragraphs(event) : event;
        if (event.type === "response.completed" || event.type === "response.incomplete") {
          terminal = true;
          break;
        }
      }
      if (!terminal) throw new AgentFailure("ai.agent_missing_end");
      // Only a complete response can rule out an effect from an advertised hosted tool.
      if (completedWithoutHostedWrites && !hostedWriteObserved) observer.nonReplayableRequests--;
    })();
  }
}

// The pinned Completions adapter decodes reasoning_content into additional_kwargs,
// but omits it when rebuilding assistant messages. Keep the originals scoped to
// this one streaming call, including after checkpoint recovery.
const assistantHistory = Symbol("deepseekAssistantHistory");
type DeepSeekOptions = OpenAIClient.RequestOptions & {
  [assistantHistory]?: AIMessage[];
};

// Some compatible gateways embed an initial <think> block in the content
// stream. Only recognize it at the beginning, never inside a code example.
class ReasoningChatModel extends ChatOpenAICompletions {
  constructor(options: ConstructorParameters<typeof ChatOpenAICompletions>[0], private readonly observer?: ModelStream) {
    super(options);
  }

  override completionWithRetry(request: OpenAIClient.Chat.ChatCompletionCreateParamsStreaming, options?: OpenAIClient.RequestOptions):
    Promise<AsyncIterable<OpenAIClient.Chat.ChatCompletionChunk>>;
  override completionWithRetry(request: OpenAIClient.Chat.ChatCompletionCreateParamsNonStreaming, options?: OpenAIClient.RequestOptions):
    Promise<OpenAIClient.Chat.ChatCompletion>;
  override async completionWithRetry(request: OpenAIClient.Chat.ChatCompletionCreateParams, options?: OpenAIClient.RequestOptions):
    Promise<AsyncIterable<OpenAIClient.Chat.ChatCompletionChunk> | OpenAIClient.Chat.ChatCompletion> {
    if (!request.stream) return super.completionWithRetry(request, options);
    // LangChain defers usage-only chunks (empty choices) until normal EOF.
    const chunks = await super.completionWithRetry(request, options);
    const observer = this.observer;
    if (!observer) return chunks;
    return { async *[Symbol.asyncIterator]() {
      for await (const chunk of chunks) {
        const usage = chunk.usage;
        if (usage) observer.recordStreamUsage(usage);
        yield chunk;
      }
    } };
  }

  override getNumTokens(content: Parameters<ChatOpenAICompletions["getNumTokens"]>[0]) {
    // The SDK estimates even after streaming. Its BPE merge is quadratic on long unbroken runs.
    // This changes only local estimates, never the transmitted content or provider usage.
    if (typeof content === "string" && content.length > 4096) {
      let run = 0;
      for (const char of content) {
        run = /\s/u.test(char) ? 0 : run + 1;
        if (run >= 4096) return Promise.resolve(textCost(content));
      }
    }
    return super.getNumTokens(content);
  }
  private phase: "start" | "thinking" | "answer" = "start";
  private pending = "";

  override async *_streamResponseChunks(...args: Parameters<ChatOpenAICompletions["_streamResponseChunks"]>) {
    this.phase = "start";
    this.pending = "";
    yield* super._streamResponseChunks(...args);
  }

  protected override _convertCompletionsDeltaToBaseMessageChunk(
    delta: Record<string, unknown>, raw: OpenAIClient.Chat.Completions.ChatCompletionChunk,
    role?: OpenAIClient.Chat.ChatCompletionRole,
  ) {
    const next = { ...delta };
    const field = [delta.reasoning_content, delta.reasoning, delta.thinking, delta.reasoning_text]
      .find(value => typeof value === "string" && value.length);
    if (field) next.reasoning_content = field;
    else if (Array.isArray(delta.reasoning_details)) {
      next.reasoning_content = delta.reasoning_details.map(item => typeof item?.text === "string" ? item.text : "").join("");
    }
    if (this.phase !== "answer" && /minimax|qwen|glm|deepseek/i.test(this.model)) {
      let part = this.pending + (typeof delta.content === "string" ? delta.content : "");
      this.pending = "";
      if (this.phase === "start") {
        if (part.startsWith("<think>")) {
          this.phase = "thinking";
          part = part.slice(7);
        } else if ("<think>".startsWith(part) && !raw.choices[0]?.finish_reason) {
          this.pending = part;
          part = "";
        } else this.phase = "answer";
      }
      if (this.phase === "thinking") {
        const end = part.indexOf("</think>");
        if (end >= 0) this.phase = "answer";
        else {
          for (let n = Math.min(7, part.length); n > 0; n--) {
            if ("</think>".startsWith(part.slice(-n))) {
              this.pending = part.slice(-n);
              part = part.slice(0, -n);
              break;
            }
          }
        }
        next.reasoning_content = end < 0 ? part : part.slice(0, end);
        part = end < 0 ? "" : part.slice(end + 8);
      }
      if (typeof delta.content === "string" || part) next.content = part;
    }
    return super._convertCompletionsDeltaToBaseMessageChunk(next, raw, role ?? "assistant");
  }
}

// LangChain chooses the token field by model name. A compatible gateway can
// explicitly require max_completion_tokens even for a custom deployment ID.
class CompletionLimitModel extends ReasoningChatModel {
  override invocationParams(options?: Parameters<ChatOpenAICompletions["invocationParams"]>[0]) {
    const params = super.invocationParams(options);
    if (params.max_tokens !== undefined) {
      params.max_completion_tokens = params.max_tokens;
      delete params.max_tokens;
    }
    return params;
  }
}

class DeepSeekChatModel extends ReasoningChatModel {
  override async *_streamResponseChunks(...args: Parameters<ChatOpenAICompletions["_streamResponseChunks"]>) {
    const [messages, options, manager] = args;
    const scoped = { ...options, [assistantHistory]: messages.filter(AIMessage.isInstance) };
    yield* super._streamResponseChunks(messages, scoped, manager);
  }

  override completionWithRetry(request: OpenAIClient.Chat.ChatCompletionCreateParamsStreaming, options?: DeepSeekOptions):
    Promise<AsyncIterable<OpenAIClient.Chat.ChatCompletionChunk>>;
  override completionWithRetry(request: OpenAIClient.Chat.ChatCompletionCreateParamsNonStreaming, options?: DeepSeekOptions):
    Promise<OpenAIClient.Chat.ChatCompletion>;
  override completionWithRetry(request: OpenAIClient.Chat.ChatCompletionCreateParams, options?: DeepSeekOptions) {
    const { [assistantHistory]: history, ...clientOptions } = options ?? {};
    if (!request.stream) return super.completionWithRetry(request, clientOptions);
    const turns = request.messages.filter(message => message.role === "assistant");
    if (history && turns.length === history.length) {
      for (const [index, turn] of turns.entries()) {
        const reasoning = history[index].additional_kwargs.reasoning_content;
        if (typeof reasoning === "string") Object.assign(turn, { reasoning_content: reasoning });
      }
    }
    return super.completionWithRetry(request, clientOptions);
  }
}

export function isDeepSeekChat(config: Configuration) {
  return config.format === "chatCompletions" && new URL(config.baseUrl).origin === "https://api.deepseek.com"
    && /^deepseek-(?:flash|v4-(?:flash|pro))$/i.test(config.model);
}

const limitKeys = ["max_tokens", "max_output_tokens", "max_completion_tokens"] as const;

export function summaryOutputBudget(contextLimit: number) {
  return Math.min(4096, Math.max(1, Math.floor(contextLimit / 4)));
}

function configuredOutputLimit(config: Configuration) {
  const values = limitKeys.map(key => config.parameters[key]).filter(value => value !== undefined);
  const [aliasLimit] = values;
  const generation = config.format === "gemini" ? config.parameters.generationConfig : undefined;
  // The Gemini converter merges the native generation settings after the aliases.
  const nativeLimit = generation && typeof generation === "object" && "maxOutputTokens" in generation
    ? generation.maxOutputTokens : undefined;
  const configured = nativeLimit === undefined ? aliasLimit : nativeLimit;
  if (values.some(value => value !== aliasLimit) || (configured !== undefined &&
    (typeof configured !== "number" || !Number.isSafeInteger(configured) || configured < 1))) {
    throw new AgentFailure("ai.agent_invalid_request");
  }
  return configured;
}

export function createModel(config: Configuration, stream: ModelStream, systemPrompt: string,
  hostedTools?: Configuration["hostedTools"]) {
  const timeout = config.modelTimeoutMs;
  const params = { ...config.parameters };
  const deepSeek = isDeepSeekChat(config);
  const completionLimit = params.max_completion_tokens !== undefined;
  const initial = configuredOutputLimit(config);
  const budgeted = <Model extends BaseChatModel>(model: Model) => {
    const profiled = config.contextFromModelProfile ? model.profile?.maxInputTokens : undefined;
    const contextLimit = profiled !== undefined && Number.isSafeInteger(profiled) && profiled > 0
      ? profiled : config.contextLimit;
    const output = initial ?? (deepSeek ? Math.min(32768, Math.floor(contextLimit / 4))
      : summaryOutputBudget(contextLimit));
    return { model, contextLimit, output };
  };
  const outputPolicy: Pick<OutputPolicy, "limit" | "source"> = {
    limit: initial,
    source: initial === undefined ? "provider_default" : "request",
  };
  for (const key of ["model", "messages", "input", "stream", "stream_options", "tools", ...limitKeys]) delete params[key];
  const common = { model: config.model, apiKey: config.apiKey, streaming: true, streamUsage: true,
    maxRetries: 0, maxConcurrency: 1, ...(initial === undefined ? {} : { maxTokens: initial }), callbacks: [stream] };
  const baseURL = config.baseUrl.replace(/\/+$/, "");
  const signatures = new Map<string, string>();
  const google = config.format === "gemini" || config.oauth?.service === "antigravity";
  const transport: typeof fetch = async (input, init) => {
    let url = input instanceof Request ? input.url : String(input);
    if (config.format === "anthropicMessages") {
      const suffix = new URL(url).pathname.endsWith("/messages/count_tokens") ? "/messages/count_tokens" : "/messages";
      url = baseURL + suffix;
    }
    if (config.format === "gemini") {
      const id = config.model.replace(/^models\//, "");
      if (config.oauth || !id || /[\\/?#%]/.test(id) || id === "." || id === ".." || typeof init?.body !== "string") {
        throw new AgentFailure("ai.agent_invalid_request");
      }
      const base = baseURL === "https://generativelanguage.googleapis.com" ? baseURL + "/v1beta" : baseURL;
      url = base + "/models/" + encodeURIComponent(id) + ":streamGenerateContent?alt=sse";
      const headers = new Headers(init.headers);
      headers.delete("authorization");
      headers.delete("content-length");
      headers.set("x-goog-api-key", config.apiKey);
      const { request } = googleBody(JSON.parse(init.body), null, signatures);
      init = { ...init, headers, body: JSON.stringify(request) };
    }
    if (config.oauth) {
      const { service, project } = config.oauth;
      const bases = { codex: "https://api.openai.com/v1", xai: "https://cli-chat-proxy.grok.com/v1",
        claude: "https://api.anthropic.com/v1", antigravity: "https://cloudcode-pa.googleapis.com/v1internal" };
      if (baseURL !== bases[service] || !url.startsWith(baseURL + "/") || typeof init?.body !== "string") {
        throw new AgentFailure("ai.agent_invalid_request");
      }
      const headers = new Headers(init.headers);
      headers.delete("x-api-key");
      headers.delete("content-length");
      const body = JSON.parse(init.body);
      if (service === "codex") {
        if (body.store === true && config.parameters.store === true) throw new AgentFailure("ai.unsupported_parameter");
        body.store = false;
        body.stream = true;
      }
      if (service === "xai") {
        if (typeof body.model !== "string" || !body.model.trim() || /[\r\n]/.test(body.model)) {
          throw new AgentFailure("ai.agent_invalid_request");
        }
        headers.set("x-xai-token-auth", "xai-grok-cli");
        headers.set("x-grok-model-override", body.model);
      }
      if (service === "claude") headers.append("anthropic-beta", "oauth-2025-04-20");
      if (service === "antigravity") {
        if (!project?.trim()) throw new AgentFailure("ai.agent_invalid_request");
        url = baseURL + ":streamGenerateContent?alt=sse";
      }
      const encoded = service === "antigravity" ? googleBody(body, project, signatures) : body;
      headers.set("authorization", "Bearer " + await stream.oauthAccess(config.apiKey));
      init = { ...init, headers, body: JSON.stringify(encoded) };
    }
    if ((stream.traceContents || stream.measureContext) && !new URL(url).pathname.endsWith("/count_tokens")) {
      // Only the JSON request body crosses the trace boundary. Headers and client configuration stay in the SDK.
      const body = typeof init?.body === "string" ? init.body : input instanceof Request ? await input.clone().text() : undefined;
      if (body) {
        const payload = JSON.parse(body);
        await stream.measureContext?.(payload);
        if (stream.traceContents) await stream.trace("inputs", config.userInstructions || body.includes("<desktop_preferences>") ? { redacted: "user preferences" } : payload);
      }
    }
    const signals = [init?.signal, stream.requestSignal].filter((signal): signal is AbortSignal => !!signal);
    const signal = AbortSignal.any(signals);
    signal.throwIfAborted();
    // Count an uncertain attempt only at the transport boundary, after local validation.
    if (stream.guardDispatch) stream.nonReplayableRequests++;
    const request = { ...init, signal, redirect: "manual" as const, dispatcher: stream.dispatcher };
    const proof = typeof request.body === "string" ? teamSourceProof(request.body) : undefined;
    if (typeof request.body === "string") {
      const expanded = stream.attachmentBody(request.body);
      if (expanded) {
        Object.assign(request, { body: expanded.stream, duplex: "half" });
        const headers = new Headers(request.headers);
        headers.set("content-length", String(expanded.length));
        request.headers = headers;
      }
    }
    const response = await stream.dispatch(url, request,
      config.callSlot !== undefined && !new URL(url).pathname.endsWith("/count_tokens"), proof);
    if (response.status >= 300 && response.status < 400) {
      await response.body?.cancel();
      throw new AgentFailure("ai.request_rejected");
    }
    if (!response.ok) stream.retryAfter = response.headers.get("retry-after");
    return google && response.ok
      ? googleStream(response, config.model, signatures, config.format === "gemini",
        usage => stream.recordUsage(usage.promptTokenCount, usage.candidatesTokenCount, usage.cachedContentTokenCount, undefined))
      : response;
  };
  const client = { baseURL, timeout, maxRetries: 0, fetch: transport };
  if (config.format === "anthropicMessages") {
    const model = new AgentAnthropicModel({ ...common, anthropicApiUrl: baseURL, invocationKwargs: params,
      clientOptions: { ...client, defaultHeaders: { Authorization: "Bearer " + config.apiKey } } }, stream);
    const selected = budgeted(model);
    if (initial === undefined && model.maxTokens > selected.contextLimit - 4096) {
      // A narrowed window can be smaller than the SDK's model-specific default.
      // Preserve the compatibility value instead of taking over the input window.
      model.maxTokens = Math.min(model.maxTokens, 4096, selected.contextLimit);
    }
    return {
      ...selected, output: model.maxTokens,
      outputPolicy: {
        limit: model.maxTokens,
        source: initial === undefined ? "protocol_default" as const : "request" as const,
      },
    };
  }
  const options = { ...common, timeout, configuration: client, modelKwargs: params };
  if (config.format === "responses") {
    const extra = params.instructions;
    if (extra != null && typeof extra !== "string") throw new AgentFailure("ai.agent_invalid_request");
    const instructions = extra ? extra + "\n\n" + systemPrompt : systemPrompt;
    return { ...budgeted(new AgentResponsesModel({ ...options, modelKwargs: { ...params, instructions } }, stream, hostedTools)), outputPolicy };
  }
  // Google usage is recorded before translation, including filtered responses.
  const observer = google ? undefined : stream;
  return { ...budgeted(deepSeek ? new DeepSeekChatModel(options, observer)
    : completionLimit ? new CompletionLimitModel(options, observer) : new ReasoningChatModel(options, observer)), outputPolicy };
}
