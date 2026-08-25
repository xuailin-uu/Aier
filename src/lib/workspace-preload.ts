import type { QueryClient } from "@tanstack/react-query";

type PromptFeatureModule = typeof import("../features/prompts");

let promptFeaturePromise: Promise<PromptFeatureModule> | null = null;

export function loadPromptFeature(): Promise<PromptFeatureModule> {
  if (!promptFeaturePromise) {
    promptFeaturePromise = import("../features/prompts").catch((error: unknown) => {
      promptFeaturePromise = null;
      throw error;
    });
  }
  return promptFeaturePromise;
}

export async function preloadWorkspaceRoute(path: string, queryClient: QueryClient): Promise<void> {
  if (path !== "/ai/prompt") return;
  try {
    const module = await loadPromptFeature();
    await module.preloadPromptExperience(queryClient);
  } catch {
    // Navigation remains functional and the route-level Suspense boundary can retry.
  }
}
