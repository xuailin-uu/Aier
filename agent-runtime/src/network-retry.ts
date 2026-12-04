import { setTimeout as sleep } from "node:timers/promises";
import { AgentFailure, errorCode, type RunControl } from "./protocol.js";
import type { ModelStream } from "./model.js";

const transient = new Set(["ai.network_failed", "ai.model_dns_failed", "ai.agent_timeout", "ai.provider_unavailable", "ai.rate_limited"]);

export function retryDelay(attempt: number, header: string | null, remaining: number, now = Date.now()) {
  if (attempt > 5 || attempt < 1) return null;
  const value = header?.trim() ?? "";
  const seconds = /^\d+$/.test(value);
  const date = !seconds && /GMT$/.test(value) ? Date.parse(value) : NaN;
  const minimum = seconds ? Number(value) * 1000 : Number.isFinite(date) ? date - now : 0;
  const delay = Math.max(500 * 2 ** (attempt - 1), minimum);
  return delay < remaining ? delay : null;
}

// Replay only this model invocation. A received chunk can contain partial tool arguments.
export async function retryModelRequest<T>(
  control: RunControl, stream: ModelStream, budgetMs: number, invoke: () => Promise<T>,
  beforeRetry: (error: unknown) => Promise<void>,
) {
  const deadline = performance.now() + budgetMs;
  const timeout = new AbortController();
  const timer = setTimeout(() => timeout.abort(new AgentFailure("ai.agent_timeout")), budgetMs);
  const limit = timeout.signal;
  const signal = AbortSignal.any([control.abort.signal, limit]);
  const initialBytes = stream.receivedBytes;
  const initialImageRequests = stream.imageRequests;
  let attempt = 0;
  stream.requestSignal = signal;
  try {
    for (;;) {
      await control.boundary();
      signal.throwIfAborted();
      stream.retryAfter = null;
      try {
        return await invoke();
      } catch (error) {
        control.abort.signal.throwIfAborted();
        if (limit.aborted) throw new AgentFailure("ai.agent_timeout");
        const code = errorCode(error);
        if (code === "ai.agent_runtime_interrupted") throw new AgentFailure("ai.agent_model_interrupted");
        if (!transient.has(code) || stream.receivedBytes !== initialBytes || stream.imageRequests !== initialImageRequests) throw error;
        const delay = retryDelay(attempt + 1, stream.retryAfter, deadline - performance.now());
        if (delay === null) throw error;
        await beforeRetry(error);
        await control.emit({ type: "reconnecting", attempt: ++attempt });
        await sleep(delay, undefined, { signal });
      }
    }
  } finally {
    clearTimeout(timer);
    stream.requestSignal = undefined;
    if (attempt && !control.abort.signal.aborted) await control.emit({ type: "reconnecting", attempt: 0 });
  }
}
