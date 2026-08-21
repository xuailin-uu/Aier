import { create } from "zustand";

import {
  workbenchItem,
  workspaceEmptyPath,
  workspaceNavigationItem,
} from "../lib/workspace-navigation";

const maxWorkspaceTabs = 12;
const defaultWorkspaceSplitRatio = 50;
const minWorkspaceSplitRatio = 25;
const maxWorkspaceSplitRatio = 75;

export type WorkspaceSplitDirection = "right" | "down";

export type WorkspaceSplit = {
  direction: WorkspaceSplitDirection;
  path: string;
  ratio: number;
};

export function normalizeWorkspaceSplitRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return defaultWorkspaceSplitRatio;
  return Math.min(maxWorkspaceSplitRatio, Math.max(minWorkspaceSplitRatio, ratio));
}

export function addWorkspaceTab(paths: readonly string[], path: string): string[] {
  if (!workspaceNavigationItem(path) || paths.includes(path)) return [...paths];
  return [...paths.slice(-(maxWorkspaceTabs - 1)), path];
}

export function removeWorkspaceTab(paths: readonly string[], path: string): string[] {
  return paths.filter((candidate) => candidate !== path);
}

export function reorderWorkspaceTabs(
  paths: readonly string[],
  activePath: string,
  overPath: string,
): string[] {
  const activeIndex = paths.indexOf(activePath);
  const overIndex = paths.indexOf(overPath);
  if (activeIndex < 0 || overIndex < 0 || activeIndex === overIndex) return [...paths];

  const reordered = [...paths];
  const [activeItem] = reordered.splice(activeIndex, 1);
  if (!activeItem) return [...paths];
  reordered.splice(overIndex, 0, activeItem);
  return reordered;
}

export function workspacePathAfterClose(paths: readonly string[], path: string): string {
  const closingIndex = paths.indexOf(path);
  if (closingIndex < 0) return paths[0] ?? workspaceEmptyPath;
  const remaining = removeWorkspaceTab(paths, path);
  return remaining[Math.min(closingIndex, remaining.length - 1)] ?? workspaceEmptyPath;
}

type WorkspaceTabsState = {
  lastWorkPath: string;
  split: WorkspaceSplit | null;
  tabPaths: string[];
  closeOtherTabs: (path: string) => void;
  closeSplit: () => void;
  closeAllTabs: () => void;
  closeTab: (path: string) => void;
  openTab: (path: string) => void;
  reorderTab: (activePath: string, overPath: string) => void;
  setSplitRatio: (ratio: number) => void;
  showEmptyWorkspace: () => void;
  splitTab: (path: string, direction: WorkspaceSplitDirection) => void;
};

export const useWorkspaceTabsStore = create<WorkspaceTabsState>((set) => ({
  lastWorkPath: workbenchItem.path,
  split: null,
  tabPaths: [workbenchItem.path],
  closeAllTabs: () => {
    set({ lastWorkPath: workspaceEmptyPath, split: null, tabPaths: [] });
  },
  closeOtherTabs: (path) => {
    if (!workspaceNavigationItem(path)) return;
    set((state) => (
      state.tabPaths.includes(path)
        ? { lastWorkPath: path, split: null, tabPaths: [path] }
        : state
    ));
  },
  closeSplit: () => {
    set({ split: null });
  },
  closeTab: (path) => {
    set((state) => ({
      split: state.split?.path === path ? null : state.split,
      tabPaths: removeWorkspaceTab(state.tabPaths, path),
    }));
  },
  openTab: (path) => {
    if (!workspaceNavigationItem(path)) return;
    set((state) => ({
      lastWorkPath: path,
      split: state.split?.path === path ? null : state.split,
      tabPaths: addWorkspaceTab(state.tabPaths, path),
    }));
  },
  reorderTab: (activePath, overPath) => {
    set((state) => ({
      tabPaths: reorderWorkspaceTabs(state.tabPaths, activePath, overPath),
    }));
  },
  setSplitRatio: (ratio) => {
    set((state) => {
      if (!state.split) return state;
      const nextRatio = normalizeWorkspaceSplitRatio(ratio);
      if (nextRatio === state.split.ratio) return state;
      return { split: { ...state.split, ratio: nextRatio } };
    });
  },
  showEmptyWorkspace: () => {
    set({ lastWorkPath: workspaceEmptyPath });
  },
  splitTab: (path, direction) => {
    if (!workspaceNavigationItem(path)) return;
    set((state) => {
      if (!state.tabPaths.includes(path)) return state;
      const ratio = state.split?.path === path
        ? state.split.ratio
        : defaultWorkspaceSplitRatio;
      return { split: { direction, path, ratio } };
    });
  },
}));
