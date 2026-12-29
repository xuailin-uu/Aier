import type { QueryClient } from "@tanstack/react-query";
import type { UiPerformancePhase, UiPerformanceSample } from "./ipc/bindings";

declare global {
  interface Window {
    __toolboxStartupTrace?: { headMs: number; longTaskMs: number; resources: number; transferBytes: number };
    __toolboxResidency?: typeof import("./workspace-resources").getWorkspaceResourceCounts;
    __toolboxUiPerformanceSamples?: () => readonly UiPerformanceSample[];
  }
}

const MAX_SAMPLES = 64;
const MAX_BATCH = 16;
const MAX_QUERIES = 64;
const ROUTE_TIMEOUT_MS = 15_000;
type Sink = (samples: UiPerformanceSample[]) => Promise<unknown>;
type Navigation = { route: string; started: number; committed: boolean; failed: boolean; overflow: boolean; queries: Set<string>; timeout: ReturnType<typeof setTimeout> };
const samples: UiPerformanceSample[] = [];
const queue: UiPerformanceSample[] = [];
let sink: Sink | undefined;
let sending = false;
let navigation: Navigation | undefined;
let activeRoute = "/workspace/empty";
let frame: number | undefined;
let startupPath: string | undefined;
let queryClient: QueryClient | undefined;

export function performanceRoute(path: string): string | null {
  const route = path.split(/[?#]/, 1)[0] ?? "";
  if (route === "/settings") return "/settings/appearance";
  return /^\/(?:overview|workspace\/empty|api|database|schedule|ai\/(?:chat|knowledge|prompt)|files\/(?:explorer|drafts)|terminal\/local|system\/(?:ports|network|environment)|settings(?:\/(?:appearance|sync|notifications|about|developer|ai\/(?:general|agent|usage|providers|models|mcp-market|plugins|web-search|translation|vector-databases|parser-engines)))?)$/.test(route) ? route : null;
}

async function flush() {
  if (sending || !sink || queue.length === 0) return;
  sending = true;
  try {
    while (queue.length && sink) await sink(queue.splice(0, MAX_BATCH));
  } catch {
    // Diagnostics must not delay navigation or retry against an old backend.
    queue.length = 0;
  } finally { sending = false; }
}

function record(phase: UiPerformancePhase, route: string, durationMs: number, succeeded = true) {
  const trace = typeof window === "undefined" ? undefined : window.__toolboxStartupTrace;
  const sample: UiPerformanceSample = {
    phase, route, durationMs: Math.round(Math.max(0, durationMs) * 100) / 100, succeeded,
    longTaskMs: Math.min(Math.round(trace?.longTaskMs ?? 0), 86_400_000),
    resourceCount: Math.min(trace?.resources ?? 0, 1_000_000),
    transferBytes: Math.min(trace?.transferBytes ?? 0, 4_000_000_000),
  };
  if (samples.length === MAX_SAMPLES) samples.shift();
  samples.push(sample);
  if (queue.length === MAX_SAMPLES) queue.shift();
  queue.push(sample);
  // Acceptance probes observe the actual paint callback in this WebView rather
  // than adding their debugging transport/polling latency to page readiness.
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("toolbox-ui-performance-sample", { detail: { ...sample } }));
  }
  void flush();
}

export function uiPerformanceSamples(): readonly UiPerformanceSample[] { return [...samples]; }

export async function traceModuleLoad<T>(route: string, load: () => Promise<T>): Promise<T> {
  const started = performance.now();
  try {
    const result = await load();
    record("routeModule", route, performance.now() - started);
    return result;
  } catch (error) {
    record("routeModule", route, performance.now() - started, false);
    throw error;
  }
}

export function beginUiNavigation(path: string) {
  const route = performanceRoute(path);
  if (!route || route === activeRoute && !navigation) return;
  if (navigation?.route === route) return;
  if (navigation) {
    if (navigation.route === startupPath) startupPath = undefined;
    clearTimeout(navigation.timeout);
  }
  if (frame !== undefined) { cancelAnimationFrame(frame); frame = undefined; }
  activeRoute = route;
  const started = performance.now();
  navigation = { route, started, committed: false, failed: false, overflow: false, queries: new Set(), timeout: setTimeout(() => {
    if (navigation?.started !== started) return;
    record("routeTimeout", route, performance.now() - started, false);
    navigation = undefined;
  }, ROUTE_TIMEOUT_MS) };
}

function scheduleReady() {
  const current = navigation;
  if (!current?.committed || current.queries.size || current.overflow || frame !== undefined) return;
  frame = requestAnimationFrame(() => {
    frame = requestAnimationFrame(() => {
      frame = undefined;
      if (navigation !== current || current.queries.size || current.overflow) return;
      if (current.route === startupPath) {
        startupPath = undefined;
        record("startupPresented", current.route, performance.now(), !current.failed);
      } else {
        record("routeReady", current.route, performance.now() - current.started, !current.failed);
      }
      clearTimeout(current.timeout);
      navigation = undefined;
    });
  });
}

export function commitUiRoute(path: string) {
  if (!navigation || navigation.route !== path || navigation.committed) return;
  navigation.committed = true;
  if (path !== startupPath) record("routeCommit", path, performance.now() - navigation.started);
  for (const query of queryClient?.getQueryCache().getAll() ?? []) {
    if (query.state.fetchStatus === "fetching" && query.getObserversCount() > 0) {
      if (navigation.queries.size < MAX_QUERIES) navigation.queries.add(query.queryHash);
      else navigation.overflow = true;
    }
  }
  scheduleReady();
}

export function installUiPerformance(client: QueryClient, send: Sink, initialPath = "/workspace/empty", counters?: Window["__toolboxResidency"]): () => void {
  queryClient = client; sink = send;
  window.__toolboxUiPerformanceSamples = uiPerformanceSamples;
  if (counters) window.__toolboxResidency = counters;
  startupPath = performanceRoute(initialPath) ?? "/workspace/empty";
  record("startupEntry", startupPath, performance.now());
  activeRoute = "";
  beginUiNavigation(startupPath);
  const unsubscribe = client.getQueryCache().subscribe(event => {
    const current = navigation;
    if (!current) return;
    const query = event.query;
    if (query.state.fetchStatus === "fetching" && query.getObserversCount() > 0) {
      if (current.queries.has(query.queryHash) || current.queries.size < MAX_QUERIES) current.queries.add(query.queryHash);
      else current.overflow = true;
    } else {
      if (current.queries.has(query.queryHash) && query.state.status === "error") current.failed = true;
      current.queries.delete(query.queryHash);
    }
    scheduleReady();
  });
  const click = (event: MouseEvent) => {
    if (event.button !== 0 || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    const target = event.target instanceof Element ? event.target.closest<HTMLElement>("a[href], [data-workspace-path]") : null;
    const path = target?.getAttribute("href") ?? target?.dataset.workspacePath;
    if (path) beginUiNavigation(path);
  };
  document.addEventListener("click", click, true);
  let disposed = false;
  const dispose = () => {
    if (disposed) return; disposed = true;
    unsubscribe(); document.removeEventListener("click", click, true);
    window.removeEventListener("pagehide", dispose);
    delete window.__toolboxUiPerformanceSamples;
    delete window.__toolboxResidency;
    if (navigation) clearTimeout(navigation.timeout);
    if (frame !== undefined) cancelAnimationFrame(frame);
    frame = undefined; startupPath = undefined; navigation = undefined; queryClient = undefined; sink = undefined; queue.length = 0;
  };
  window.addEventListener("pagehide", dispose, { once: true });
  return dispose;
}
