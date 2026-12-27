import { create } from "zustand";

import {
  isSystemPath,
  systemWorkspacePath,
  type SystemPath,
  workspaceEmptyPath,
  workspaceTabPath,
  workspaceNavigationItem,
} from "../lib/workspace-navigation";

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
  // The navigation registry already bounds unique tab keys. Never evict a live tab.
  return [...paths, path];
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

export type WorkspacePane = "primary" | "split";

export type WorkspaceLayout = {
  systemPath: SystemPath;
  focusedPane: WorkspacePane;
  lastWorkPath: string;
  split: WorkspaceSplit | null;
  tabPaths: string[];
};

type WorkspaceTabsState = WorkspaceLayout & {
  focusPane: (pane: WorkspacePane) => void;
  selectSystemSection: (path: SystemPath) => void;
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

export function workspaceTabRoute(tab: string): string {
  return tab === systemWorkspacePath ? useWorkspaceTabsStore.getState().systemPath : tab;
}

const emptyLayout: WorkspaceLayout = {
  systemPath: systemWorkspacePath,
  focusedPane: "primary",
  lastWorkPath: workspaceEmptyPath,
  split: null,
  tabPaths: [],
};

export const useWorkspaceTabsStore = create<WorkspaceTabsState>((set) => ({
  ...emptyLayout,
  focusPane: (pane) => {
    set(state => state.focusedPane === pane || (pane === "split" && !state.split)
      ? state : { focusedPane: pane });
  },
  selectSystemSection: (path) => {
    set(state => state.split?.path === systemWorkspacePath
      ? { systemPath: path, focusedPane: "split" }
      : state);
  },
  closeAllTabs: () => {
    set(emptyLayout);
  },
  closeOtherTabs: (path) => {
    if (!workspaceNavigationItem(path)) return;
    set((state) => (
      state.tabPaths.includes(path)
        ? { ...emptyLayout, lastWorkPath: workspaceTabRoute(path), tabPaths: [path],
            systemPath: path === systemWorkspacePath ? state.systemPath : systemWorkspacePath }
        : state
    ));
  },
  closeSplit: () => {
    set({ split: null, focusedPane: "primary" });
  },
  closeTab: (path) => {
    set((state) => {
      const split = state.split?.path === path ? null : state.split;
      const primaryClosed = workspaceTabPath(state.lastWorkPath) === path;
      const remaining = state.tabPaths.filter(tab => tab !== split?.path);
      return {
        lastWorkPath: primaryClosed ? workspaceTabRoute(workspacePathAfterClose(remaining, path)) : state.lastWorkPath,
        focusedPane: split && !primaryClosed ? state.focusedPane : "primary",
        systemPath: path === systemWorkspacePath ? systemWorkspacePath : state.systemPath,
        split,
        tabPaths: removeWorkspaceTab(state.tabPaths, path),
      };
    });
  },
  openTab: (path) => {
    const tab = workspaceTabPath(path);
    if (!workspaceNavigationItem(tab)) return;
    set((state) => {
      if (state.lastWorkPath === path && state.tabPaths.includes(tab) && state.split?.path !== tab) return state;
      return {
        lastWorkPath: path,
        focusedPane: "primary",
        systemPath: isSystemPath(path) ? path : state.systemPath,
        split: state.split?.path === tab ? null : state.split,
        tabPaths: addWorkspaceTab(state.tabPaths, tab),
      };
    });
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
    set(state => state.lastWorkPath === workspaceEmptyPath ? state : { lastWorkPath: workspaceEmptyPath, focusedPane: "primary" });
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
