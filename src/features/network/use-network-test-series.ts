import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { toast } from "sonner";
import type { SpeedTestResult } from "../../lib/ipc/bindings";
import { runSpeedTestSeries, type SpeedTestSample } from "./speed-test-series";
import { speedHistoryLimit } from "./model";

export function useNetworkTestSeries(
  active: boolean,
  sites: readonly { id: string; url: string }[] | undefined,
  scope: "speed" | "latency",
  probe: (id: string) => Promise<SpeedTestResult>,
) {
  const [running, setRunning] = useState<Set<string>>(new Set());
  const [results, setResults] = useState<Map<string, SpeedTestSample[]>>(new Map());
  const controllerRef = useRef<AbortController | null>(null);
  const batchRef = useRef<Promise<void> | null>(null);

  const run = useCallback((ids: string[]) => {
    if (!active || ids.length === 0 || controllerRef.current) return;
    const controller = new AbortController();
    controllerRef.current = controller;
    const previous = batchRef.current;
    const batch: Promise<void> = (async () => {
      // A fast hide/show or StrictMode remount must wait for old native requests
      // to finish before reusing their site IDs. No second series can overlap.
      await previous;
      if (controller.signal.aborted) return;
      setRunning(new Set(ids));
      setResults((current) => {
        const next = new Map(current);
        ids.forEach((id) => next.set(id, Array.from<SpeedTestSample>({ length: speedHistoryLimit })));
        return next;
      });
      const failedRequests = await runSpeedTestSeries({
        siteIds: ids,
        signal: controller.signal,
        scope,
        probe,
        onSample: (id, index, sample) => setResults((current) => {
          const next = new Map(current);
          const history = [...(next.get(id) ?? Array.from<SpeedTestSample>({ length: speedHistoryLimit }))];
          history[index] = sample;
          next.set(id, history);
          return next;
        }),
        onSiteFinished: (id) => setRunning((current) => {
          const next = new Set(current);
          next.delete(id);
          return next;
        }),
      });
      if (!controller.signal.aborted && failedRequests > 0) {
        toast.error("部分测速请求未完成", { description: `${failedRequests} 次请求失败，可重新测速。` });
      }
    })().finally(() => {
      if (controllerRef.current === controller) controllerRef.current = null;
      if (batchRef.current === batch) batchRef.current = null;
    });
    batchRef.current = batch;
  }, [active, scope, probe]);

  useLayoutEffect(() => {
    if (!active || !sites?.length) {
      setRunning(current => current.size ? new Set() : current);
      setResults(current => current.size ? new Map() : current);
      return;
    }
    run(sites.map((site) => site.id));
    return () => {
      controllerRef.current?.abort();
      controllerRef.current = null;
    };
  }, [active, sites, run]);

  return { running, results, setResults, run };
}
