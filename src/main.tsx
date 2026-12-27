import { installControlInput } from "./lib/control-input";
import { StrictMode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import "@fontsource-variable/jetbrains-mono/wght.css";

import { App } from "./app/App";
import { getWorkspaceResourceCounts, loadWorkspaceHandoff, resumeWorkspace } from "./lib/workspace-resources";
import { installReactPerformanceBudget } from "./lib/react-performance-budget";
import { installUiPerformance } from "./lib/ui-performance";
import { isTauri } from "@tauri-apps/api/core";
import { commands, type FrontendDiagnosticFrame, type FrontendDiagnosticKind } from "./lib/ipc/bindings";
import { scheduleStartupWarmup } from "./lib/startup-warmup";
import { preloadWorkspaceRoute } from "./lib/workspace-preload";
import "./styles/tokens.css";
import "./styles/app.css";

if (isTauri()) {
  let reporting = false;
  function report(kind: FrontendDiagnosticKind, error: unknown) {
    if (reporting) return;
    reporting = true;
    const frames: FrontendDiagnosticFrame[] = [];
    if (error instanceof Error && typeof error.stack === "string") {
      for (const frame of error.stack.split("\n").slice(1, 25)) {
        const location = /:(\d+):(\d+)\)?$/u.exec(frame);
        if (location) frames.push({ line: Number(location[1]), column: Number(location[2]) });
      }
    }
    void commands.developerLogFrontendError(kind, frames).catch(() => undefined).finally(() => {
      reporting = false;
    });
  }
  const onError = (event: ErrorEvent) => report("error", event.error);
  const onRejection = (event: PromiseRejectionEvent) => report("unhandledRejection", event.reason);
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  const unmount = () => {
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
    window.removeEventListener("pagehide", unmount);
  };
  window.addEventListener("pagehide", unmount, { once: true });
  import.meta.hot?.dispose(unmount);
}

const rootElement = document.getElementById("root");
if (import.meta.env.DEV) {
  const releaseTimingBudget = installReactPerformanceBudget();
  import.meta.hot?.dispose(releaseTimingBudget);
}
const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      refetchOnWindowFocus: false,
      retry: false,
      staleTime: 10_000,
    },
  },
});

if (!rootElement) {
  throw new Error("应用根节点不存在");
}

const root = createRoot(rootElement);

function mountWorkspace() {
  const disposeControlInput = installControlInput();
  import.meta.hot?.dispose(disposeControlInput);
  const initialPath = resumeWorkspace(window.__toolboxResumeGeneration);
  const releaseUiPerformance = installUiPerformance(queryClient, async (samples) => {
    const result = await commands.recordFrontendPerformance(samples);
    if (result.status === "error") throw result.error;
  }, initialPath, getWorkspaceResourceCounts);
  import.meta.hot?.dispose(releaseUiPerformance);
  // The initial route is authoritative only after the workspace handoff.
  // Keep the import inside startup timing and parallel to mounting the shell.
  if (initialPath === "/overview") void preloadWorkspaceRoute(initialPath, queryClient);
  if (initialPath === "/system/ports") {
    const releaseStartupWarmup = scheduleStartupWarmup(queryClient, initialPath);
    window.addEventListener("pagehide", releaseStartupWarmup, { once: true });
    import.meta.hot?.dispose(() => { window.removeEventListener("pagehide", releaseStartupWarmup); releaseStartupWarmup(); });
  }

  root.render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={[initialPath]}>
          <App />
        </MemoryRouter>
      </QueryClientProvider>
    </StrictMode>,
  );
}

async function openWorkspace() {
  const generation = window.__toolboxResumeGeneration;
  if (generation && !await loadWorkspaceHandoff(generation, window.__toolboxDraftPending)) {
    const { ConfirmDialog } = await import("./components/ui/ConfirmDialog");
    const prompt = (pending: boolean) => root.render(
      <ConfirmDialog open title="暂时无法恢复工作区"
        description="可以重新读取宿主保存的状态。取消后只打开概览，原记录会保留到本次应用退出。"
        confirmLabel="重新读取" confirmVariant="primary" pending={pending}
        onConfirm={async () => { prompt(true); await openWorkspace(); }}
        onOpenChange={open => { if (!open) mountWorkspace(); }} />,
    );
    prompt(false);
    return;
  }
  mountWorkspace();
}

void openWorkspace();
