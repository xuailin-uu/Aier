import { setTimeout as sleep } from "node:timers/promises";
import { runtimeDefaults, AgentFailure, errorCode, type OutputPolicy, type RunControl } from "./protocol.js";
import type { ModelStream } from "./model.js";

const transient = new Set(["ai.network_failed", "ai.model_dns_failed", "ai.agent_timeout", "ai.provider_unavailable", "ai.rate_limited"]);
const interruptedOutput = new Set(["ai.agent_missing_end", "ai.agent_incomplete_response", "ai.agent_model_interrupted",
  "ai.agent_continuation_mismatch", "ai.agent_empty_response", "ai.agent_output_limit", "ai.provider_stream_failed"]);

type Recovery = { action: NonNullable<OutputPolicy["recovery"]>; prepare?: () => Promise<void> };

export function retryDelay(attempt: number, header: string | null, remaining: number, now = Date.now(), retries = runtimeDefaults.MODEL_RETRIES, baseMs = runtimeDefaults.RETRY_BASE_MS) {
  if (attempt > retries || attempt < 1) return null;
  const value = header?.trim() ?? "";
  const seconds = /^\d+$/.test(value);
  const date = !seconds && /GMT$/.test(value) ? Date.parse(value) : NaN;
  const minimum = seconds ? Number(value) * 1000 : Number.isFinite(date) ? date - now : 0;
  const delay = Math.max(baseMs * 2 ** (attempt - 1), minimum);
  return delay < remaining ? delay : null;
}

export async function retryModelRequest<T>(
  control: RunControl, stream: ModelStream, budgetMs: number, invoke: () => Promise<T>,
  beforeRetry: (error: unknown, action: Recovery["action"]) => Promise<void>, allowLocalContinuation = false, params = runtimeDefaults,
  recoverInterrupted?: () => Recovery | undefined, branchSignal?: AbortSignal,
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
  const signal = AbortSignal.any([control.abort.signal, limit, ...(branchSignal ? [branchSignal] : [])]);
  let attempt = 0;
  stream.requestSignal = signal;
  try {
    for (;;) {
      await control.boundary();
      signal.throwIfAborted();
      stream.retryAfter = null;
      const initialBytes = stream.receivedBytes;
      const guardedAttempts = stream.nonReplayableRequests;
      try {
        const result = await invoke();
        signal.throwIfAborted();
        return result;
      } catch (error) {
        // An aborted stream may end cleanly in the SDK and look like a missing end frame.
        signal.throwIfAborted();
        const code = errorCode(error);
        if (code === "ai.agent_runtime_interrupted") throw new AgentFailure("ai.agent_model_interrupted", undefined, { cause: error });
        if (!transient.has(code) && !interruptedOutput.has(code)) throw error;
        const guarded = stream.nonReplayableRequests !== guardedAttempts;
        if (guarded && (!allowLocalContinuation || stream.continueFromLocalHistory)) throw error;
        const interrupted = stream.receivedBytes !== initialBytes || interruptedOutput.has(code);
        const recovery: Recovery | undefined = interrupted ? recoverInterrupted?.() : { action: "retry_step" };
        if (!recovery) throw error;
        const delay = retryDelay(attempt + 1, stream.retryAfter, deadline - performance.now(), Date.now(), params.MODEL_RETRIES, params.RETRY_BASE_MS);
        if (delay === null) throw error;
        // Keep the original retry budget even when the next request must be
        // rebuilt without provider state or write-capable tools.
        if (guarded) stream.continueFromLocalHistory = true;
        await beforeRetry(error, recovery.action);
        await control.emit({ type: "reconnecting", attempt: ++attempt });
        await sleep(delay, undefined, { signal });
        signal.throwIfAborted();
        await recovery.prepare?.();
      }
    }
  } catch (error) {
    control.abort.signal.throwIfAborted();
    if (limit.aborted) {
      // A worker restart after a retry would run this step with a fresh retry budget.
      throw new AgentFailure(attempt === 0 ? "ai.agent_model_timeout" : "ai.agent_timeout");
    }
    if (branchSignal?.aborted) throw stream.requestAbortReason;
    throw error;
  } finally {
    stream.onStreamProgress = undefined;
    clearTimeout(timer);
    stream.requestSignal = undefined;
    if (attempt && !control.abort.signal.aborted) await control.emit({ type: "reconnecting", attempt: 0 });
  }
}
