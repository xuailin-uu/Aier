import { ChatOpenAICompletions, ChatOpenAIResponses, type OpenAIClient } from "@langchain/openai";
import { ChatAnthropic } from "@langchain/anthropic";
import { BaseCallbackHandler, type HandleLLMNewTokenCallbackFields, type NewTokenIndices } from "@langchain/core/callbacks/base";
import { AgentFailure, errorCode, type Configuration, type RunControl } from "./protocol.js";

export class ModelStream extends BaseCallbackHandler {
  name = "desktop_model_stream";
  private providerBytes = 0;
  get receivedBytes(): number { return this.providerBytes; }
  requestSignal: AbortSignal | undefined;
  retryAfter: string | null = null;
  textBytes = 0;
  step = 0;
  private lastTextStep = 0;
  constructor(private readonly control: RunControl, readonly traceContents = false, private readonly visible = true) {
    super({ _awaitHandler: true, raiseError: true });
  }
  async trace(field: "inputs" | "outputs", content: unknown) {
    if (this.traceContents) await this.control.emit({ type: "modelTrace", step: this.step, field, content });
  }
  async handleLLMNewToken(token: string, _idx: NewTokenIndices, _run: string,
    _parent?: string, _tags?: string[], fields?: HandleLLMNewTokenCallbackFields) {
    this.control.abort.signal.throwIfAborted();
    const chunk = fields?.chunk;
    const message = chunk && "message" in chunk ? chunk.message : undefined;
    const size = JSON.stringify(message ? [message.content, message.additional_kwargs,
      "tool_call_chunks" in message ? message.tool_call_chunks : []] : token);
    this.providerBytes += Buffer.byteLength(size);
    const text = message ? message.text : token;
    const delta = text && this.lastTextStep && this.lastTextStep !== this.step ? "\n\n" + text : text;
    this.textBytes += Buffer.byteLength(delta);
    if (this.providerBytes > 8 * 1024 * 1024 || this.textBytes > 2 * 1024 * 1024) {
      const error = new AgentFailure("ai.response_too_large");
      this.control.stop(error);
      throw error;
    }
    await this.control.emit({ type: "activity" });
    if (delta && this.visible) {
      this.lastTextStep = this.step;
      await this.control.emit({ type: "delta", text: delta });
    }
  }
}

// The pinned LangChain chunk converter skips response.failed and error events.
// Inspect terminal events after the SDK decodes SSE and before it converts successful chunks.
class AgentResponsesModel extends ChatOpenAIResponses {
  override invocationParams(options?: Parameters<ChatOpenAIResponses["invocationParams"]>[0] & { desktopMemory?: string }) {
    const params = super.invocationParams(options);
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
    const events = await super.completionWithRetry(request, options);
    return (async function* () {
      for await (const event of events) {
        if (event.type === "response.failed" || event.type === "error") {
          const reason = errorCode(event.type === "error" ? event : event.response.error);
          throw new AgentFailure(reason === "ai.agent_runtime_interrupted" ? "ai.provider_stream_failed" : reason);
        }
        yield event;
      }
    })();
  }
}

export function createModel(config: Configuration, stream: ModelStream, systemPrompt: string, timeout = 60_000) {
  const params = { ...config.parameters };
  for (const key of ["model", "messages", "input", "stream", "stream_options", "tools"]) delete params[key];
  const output = params.max_output_tokens ?? params.max_tokens ?? Math.min(4096, Math.max(1, Math.floor(config.contextLimit / 4)));
  if (typeof output !== "number" || !Number.isSafeInteger(output) || output < 1) throw new AgentFailure("ai.agent_invalid_request");
  delete params.max_output_tokens;
  delete params.max_tokens;
  const common = { model: config.model, apiKey: config.apiKey, streaming: true, streamUsage: true,
    maxRetries: 0, maxConcurrency: 1, maxTokens: output, callbacks: [stream] };
  const baseURL = config.baseUrl.replace(/\/+$/, "");
  const transport: typeof fetch = async (input, init) => {
    let url = input instanceof Request ? input.url : String(input);
    if (config.format === "anthropicMessages") {
      const suffix = new URL(url).pathname.endsWith("/messages/count_tokens") ? "/messages/count_tokens" : "/messages";
      url = baseURL + suffix;
    }
    if (stream.traceContents && !new URL(url).pathname.endsWith("/count_tokens")) {
      // Only the JSON request body crosses the trace boundary. Headers and client configuration stay in the SDK.
      const body = typeof init?.body === "string" ? init.body : input instanceof Request ? await input.clone().text() : undefined;
      if (body) await stream.trace("inputs", JSON.parse(body));
    }
    const signals = [init?.signal, stream.requestSignal].filter((signal): signal is AbortSignal => !!signal);
    const response = await fetch(url, { ...init, signal: AbortSignal.any(signals), redirect: "manual" });
    if (response.status >= 300 && response.status < 400) {
      await response.body?.cancel();
      throw new AgentFailure("ai.request_rejected");
    }
    if (!response.ok) stream.retryAfter = response.headers.get("retry-after");
    return response;
  };
  const client = { baseURL, timeout, maxRetries: 0, fetch: transport };
  if (config.format === "anthropicMessages") {
    return { output, model: new ChatAnthropic({ ...common, anthropicApiUrl: baseURL, invocationKwargs: params,
      clientOptions: { ...client, defaultHeaders: { Authorization: "Bearer " + config.apiKey } } }) };
  }
  const options = { ...common, timeout, configuration: client, modelKwargs: params };
  if (config.format === "responses") {
    const extra = params.instructions;
    if (extra != null && typeof extra !== "string") throw new AgentFailure("ai.agent_invalid_request");
    const instructions = extra ? extra + "\n\n" + systemPrompt : systemPrompt;
    return { output, model: new AgentResponsesModel({ ...options, modelKwargs: { ...params, instructions } }) };
  }
  return { output, model: new ChatOpenAICompletions(options) };
}
