import { StrictMode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import "@fontsource-variable/jetbrains-mono/wght.css";

import { App } from "./app/App";
import { resumeWorkspace } from "./lib/workspace-resources";
import { installReactPerformanceBudget } from "./lib/react-performance-budget";
import { installUiPerformance } from "./lib/ui-performance";
import { commands } from "./lib/ipc/bindings";
import { scheduleStartupWarmup } from "./lib/startup-warmup";
import "./styles/tokens.css";
import "./styles/app.css";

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

const releaseUiPerformance = installUiPerformance(queryClient, async (samples) => {
  const result = await commands.recordFrontendPerformance(samples);
  if (result.status === "error") throw result.error;
});
import.meta.hot?.dispose(releaseUiPerformance);
const releaseStartupWarmup = scheduleStartupWarmup(queryClient);
window.addEventListener("pagehide", releaseStartupWarmup, { once: true });
import.meta.hot?.dispose(() => { window.removeEventListener("pagehide", releaseStartupWarmup); releaseStartupWarmup(); });

if (!rootElement) {
  throw new Error("应用根节点不存在");
}

const initialPath = resumeWorkspace();
createRoot(rootElement).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <MemoryRouter initialEntries={[initialPath]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>
  </StrictMode>,
);
