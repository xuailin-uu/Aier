import type { SpeedTestResult } from "../../lib/ipc/bindings";
import { speedHistoryLimit } from "./model";

export type SpeedTestSample = SpeedTestResult | null | undefined;

// A route can fully unmount and reopen while its last native command is ending.
// Keep only actual in-flight requests here (at most the configured site count),
// so the next component instance waits rather than sending a duplicate request.
const inFlightProbes = new Map<string, Promise<SpeedTestResult>>();

async function probeSite(
  siteId: string,
  scope: "speed" | "latency",
  signal: AbortSignal,
  probe: (siteId: string) => Promise<SpeedTestResult>,
): Promise<SpeedTestResult> {
  const key = `${scope}:${siteId}`;
  let previous = inFlightProbes.get(key);
  while (previous) {
    await previous.catch(() => undefined);
    signal.throwIfAborted();
    previous = inFlightProbes.get(key);
  }
  signal.throwIfAborted();
  const request = probe(siteId);
  inFlightProbes.set(key, request);
  try {
    return await request;
  } finally {
    if (inFlightProbes.get(key) === request) inFlightProbes.delete(key);
  }
}

export async function runSpeedTestSeries({
  siteIds,
  scope = "speed",
  signal,
  probe,
  onSample,
  onSiteFinished,
}: {
  siteIds: readonly string[];
  scope?: "speed" | "latency";
  signal: AbortSignal;
  probe: (siteId: string) => Promise<SpeedTestResult>;
  onSample: (siteId: string, index: number, result: SpeedTestResult | null) => void;
  onSiteFinished: (siteId: string) => void;
}): Promise<number> {
  let failedRequests = 0;
  // Each site owns one request at a time. Slow sites never hold up other sites,
  // and cancellation stops subsequent rounds after the current bounded IPC ends.
  await Promise.all(siteIds.map(async (siteId) => {
    for (let index = 0; index < speedHistoryLimit && !signal.aborted; index += 1) {
      let result: SpeedTestResult | null;
      try {
        result = await probeSite(siteId, scope, signal, probe);
      } catch {
        result = null;
        failedRequests += 1;
      }
      if (signal.aborted) return;
      onSample(siteId, index, result);
    }
    if (!signal.aborted) onSiteFinished(siteId);
  }));
  return failedRequests;
}
