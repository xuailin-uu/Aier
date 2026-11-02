import { StrictMode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import "@fontsource-variable/jetbrains-mono/wght.css";

import { App } from "./app/App";
import { workspaceEmptyPath } from "./lib/workspace-navigation";
import { installReactPerformanceBudget } from "./lib/react-performance-budget";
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

if (!rootElement) {
  throw new Error("应用根节点不存在");
}

createRoot(rootElement).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <MemoryRouter initialEntries={[workspaceEmptyPath]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>
  </StrictMode>,
);
