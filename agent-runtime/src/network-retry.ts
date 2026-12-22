import { setTimeout as sleep } from "node:timers/promises";
import { runtimeDefaults, AgentFailure, errorCode, type RunControl } from "./protocol.js";
import type { ModelStream } from "./model.js";

const transient = new Set(["ai.network_failed", "ai.model_dns_failed", "ai.agent_timeout", "ai.provider_unavailable", "ai.rate_limited"]);

export function retryDelay(attempt: number, header: string | null, remaining: number, now = Date.now(), retries = runtimeDefaults.MODEL_RETRIES, baseMs = runtimeDefaults.RETRY_BASE_MS) {
  if (attempt > retries || attempt < 1) return null;
  const value = header?.trim() ?? "";
  const seconds = /^\d+$/.test(value);
  const date = !seconds && /GMT$/.test(value) ? Date.parse(value) : NaN;
  const minimum = seconds ? Number(value) * 1000 : Number.isFinite(date) ? date - now : 0;
  const delay = Math.max(baseMs * 2 ** (attempt - 1), minimum);
  return delay < remaining ? delay : null;
}

// Replay only this model invocation. A received chunk can contain partial tool arguments.
export async function retryModelRequest<T>(
  control: RunControl, stream: ModelStream, budgetMs: number, invoke: () => Promise<T>,
  beforeRetry: (error: unknown) => Promise<void>, allowLocalContinuation = false, params = runtimeDefaults,
) {
  let deadline = performance.now() + budgetMs;
  const timeout = new AbortController();
  const timer = setTimeout(() => timeout.abort(new AgentFailure("ai.agent_model_timeout")), budgetMs);
  // Waiting and retries share a deadline. Only real response progress renews it.
  stream.onStreamProgress = () => {
    if (timeout.signal.aborted) return;
    deadline = performance.now() + budgetMs;
    timer.refresh();
  };
  const limit = timeout.signal;
  const signal = AbortSignal.any([control.abort.signal, limit]);
  const initialBytes = stream.receivedBytes;
  let guardedAttempts = stream.nonReplayableRequests;
  let attempt = 0;
  stream.requestSignal = signal;
  try {
    for (;;) {
      await control.boundary();
      signal.throwIfAborted();
      stream.retryAfter = null;
      try {
        const result = await invoke();
        signal.throwIfAborted();
        return result;
      } catch (error) {
        control.abort.signal.throwIfAborted();
        limit.throwIfAborted();
        const code = errorCode(error);
        if (code === "ai.agent_runtime_interrupted") throw new AgentFailure("ai.agent_model_interrupted", undefined, { cause: error });
        if (!transient.has(code) || stream.receivedBytes !== initialBytes) throw error;
        const guarded = stream.nonReplayableRequests !== guardedAttempts;
        if (guarded && (!allowLocalContinuation || stream.continueFromLocalHistory)) throw error;
        const delay = retryDelay(attempt + 1, stream.retryAfter, deadline - performance.now(), Date.now(), params.MODEL_RETRIES, params.RETRY_BASE_MS);
        if (delay === null) throw error;
        // Keep the original retry budget even when the next request must be
        // rebuilt without provider state or write-capable tools.
        if (guarded) {
          stream.continueFromLocalHistory = true;
          guardedAttempts = stream.nonReplayableRequests;
        }
        await beforeRetry(error);
        await control.emit({ type: "reconnecting", attempt: ++attempt });
        await sleep(delay, undefined, { signal });
      }
    }
  } catch (error) {
    control.abort.signal.throwIfAborted();
    if (limit.aborted) throw new AgentFailure("ai.agent_model_timeout");
    throw error;
  } finally {
    stream.onStreamProgress = undefined;
    clearTimeout(timer);
    stream.requestSignal = undefined;
    if (attempt && !control.abort.signal.aborted) await control.emit({ type: "reconnecting", attempt: 0 });
  }
}
