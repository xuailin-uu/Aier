import type { QueryClient } from "@tanstack/react-query";

import { commands } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";

type PromptMarkdownModule = typeof import("./PromptMarkdown");
type PromptEditorModule = typeof import("../quick-drafts/markdown-editor");

type IdleWindow = Window & {
  cancelIdleCallback?: (handle: number) => void;
  requestIdleCallback?: (callback: () => void, options?: { timeout: number }) => number;
};

export const promptLibraryQueryKey = ["prompts", "library"] as const;

let promptMarkdownModulePromise: Promise<PromptMarkdownModule> | null = null;
let promptEditorModulePromise: Promise<PromptEditorModule> | null = null;

export function loadPromptEditorModule(): Promise<PromptEditorModule> {
  if (!promptEditorModulePromise) {
    promptEditorModulePromise = import("../quick-drafts/markdown-editor").catch((error: unknown) => {
      promptEditorModulePromise = null;
      throw error;
    });
  }
  return promptEditorModulePromise;
}

export function loadPromptMarkdownModule(): Promise<PromptMarkdownModule> {
  if (!promptMarkdownModulePromise) {
    promptMarkdownModulePromise = import("./PromptMarkdown").catch((error: unknown) => {
      promptMarkdownModulePromise = null;
      throw error;
    });
  }
  return promptMarkdownModulePromise;
}

export function promptLibraryQueryOptions() {
  return {
    queryKey: promptLibraryQueryKey,
    queryFn: () => commandData(commands.listPromptLibrary()),
    staleTime: 30_000,
    // Share a completed navigation preload with the picker, but keep no
    // unobserved prompt bodies beyond the existing freshness window.
    gcTime: 30_000,
  };
}

export async function preloadPromptEditor(): Promise<void> {
  try {
    await loadPromptEditorModule();
  } catch {
    // Preloading is opportunistic. The visible Suspense boundary owns retry/error behavior.
  }
}

export async function preloadPromptExperience(queryClient: QueryClient): Promise<void> {
  await Promise.allSettled([
    queryClient.prefetchQuery(promptLibraryQueryOptions()),
    preloadPromptEditor(),
  ]);
}

export function schedulePromptEditorPreload(): () => void {
  const idleWindow = window as IdleWindow;
  if (idleWindow.requestIdleCallback) {
    const handle = idleWindow.requestIdleCallback(
      () => void preloadPromptEditor(),
      { timeout: 1_200 },
    );
    return () => idleWindow.cancelIdleCallback?.(handle);
  }

  const handle = window.setTimeout(() => void preloadPromptEditor(), 240);
  return () => window.clearTimeout(handle);
}
