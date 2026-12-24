import { loadFeatureTheme } from "../components/shell/feature-theme-loader";
import { traceModuleLoad } from "./ui-performance";
import type { QueryClient } from "@tanstack/react-query";

type PromptFeatureModule = typeof import("../features/prompts");

let promptFeaturePromise: Promise<PromptFeatureModule> | null = null;

export function loadPromptFeature(): Promise<PromptFeatureModule> {
  if (!promptFeaturePromise) {
    promptFeaturePromise = traceModuleLoad("/ai/prompt", () => import("../features/prompts")).catch((error: unknown) => {
      promptFeaturePromise = null;
      throw error;
    });
  }
  return promptFeaturePromise;
}

// Shared by navigation intent and React.lazy. This finite registry loads code
// only; hovering a route must not mount it or start terminals/network tasks.
export const workspaceFeatureLoaders = {
  "/overview": () => traceModuleLoad("/overview", () => import("../features/overview")),
  "/api": () => traceModuleLoad("/api", () => import("../features/api-capture")),
  "/database": () => traceModuleLoad("/database", () => import("../features/database")),
  "/schedule": () => traceModuleLoad("/schedule", () => import("../features/schedule")),
  "/terminal/local": () => traceModuleLoad("/terminal/local", () => import("../features/local-terminal")),
  "/ai/chat": () => traceModuleLoad("/ai/chat", () => import("../features/ai-chat")),
  "/ai/knowledge": () => traceModuleLoad("/ai/knowledge", () => import("../features/knowledge")),
  "/ai/prompt": loadPromptFeature,
  "/files/explorer": () => traceModuleLoad("/files/explorer", () => import("../features/file-manager")),
  "/files/drafts": () => traceModuleLoad("/files/drafts", () => import("../features/cloud-documents")),
  "/system/ports": () => traceModuleLoad("/system/ports", () => import("../features/port-processes")),
  "/system/network": () => traceModuleLoad("/system/network", () => import("../features/network")),
  "/system/environment": () => traceModuleLoad("/system/environment", () => import("../features/environment-variables")),
};

const MAX_WORKSPACE_PRELOADS = 2;
const preloadingPaths = new Set<string>();

export async function preloadWorkspaceRoute(path: string, queryClient: QueryClient): Promise<void> {
  if (!Object.hasOwn(workspaceFeatureLoaders, path)
    || preloadingPaths.has(path) || preloadingPaths.size >= MAX_WORKSPACE_PRELOADS) return;
  preloadingPaths.add(path);
  try {
    if (path === "/ai/prompt") {
      const [module] = await Promise.all([loadPromptFeature(), loadFeatureTheme()]);
      await module.preloadPromptExperience(queryClient);
    } else if (path === "/system/ports") {
      const [module] = await Promise.all([workspaceFeatureLoaders["/system/ports"](), loadFeatureTheme()]);
      await module.preloadPortProcesses(queryClient);
    } else if (path === "/system/network") {
      const [module] = await Promise.all([workspaceFeatureLoaders["/system/network"](), loadFeatureTheme()]);
      await module.preloadNetworkMonitor(queryClient);
    } else if (Object.hasOwn(workspaceFeatureLoaders, path)) {
      await Promise.all([workspaceFeatureLoaders[path as keyof typeof workspaceFeatureLoaders](), loadFeatureTheme()]);
    }
  } catch {
    // Navigation remains functional and the route-level Suspense boundary can retry.
  } finally {
    preloadingPaths.delete(path);
  }
}
