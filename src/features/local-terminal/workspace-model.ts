import { removeSplit, splitsFor } from "./pane-layout";
import type {
  SessionColor,
  ShellKind,
  TerminalPaneSnapshot,
  TerminalTabSnapshot,
  TerminalWorkspaceSnapshot,
} from "../../lib/ipc/bindings";

export type WorkspaceAction =
  | { type: "activateTab"; tabId: string }
  | { type: "activatePane"; tabId: string; paneId: string }
  | { type: "addTab"; shellKind: ShellKind; cwd?: string | null; title?: string; localAssetId?: string | null; terminalAssetId?: string | null }
  | { type: "closeTab"; tabId: string }
  | { type: "renameTab"; tabId: string; title: string }
  | { type: "setTabColor"; tabId: string; color: SessionColor }
  | { type: "splitTab"; sourceId?: string; down?: boolean; tabId: string; shellKind: ShellKind; cwd?: string | null; terminalAssetId?: string | null }
  | { type: "closePane"; tabId: string; paneId: string }
  | { type: "setSplitRatio"; index?: number; tabId: string; ratio: number }
  | { type: "setFileTreeWidth"; width: number }
  | { type: "setPaneCwd"; paneId: string; cwd: string | null };

export const WORKSPACE_SCHEMA_VERSION = 1;

function id(prefix: string): string {
  const value = globalThis.crypto?.randomUUID?.() ?? Math.random().toString(36).slice(2);
  return `${prefix}-${value}`;
}

export function shellLabel(kind: ShellKind): string {
  switch (kind) {
    case "powerShell7":
      return "PowerShell 7";
    case "windowsPowerShell":
      return "Windows PowerShell";
    case "bash":
      return "Bash";
    case "cmd":
      return "CMD";
    case "wslDefault":
      return "WSL";
  }
}

export function shellTabLabel(kind: ShellKind): string {
  switch (kind) {
    case "powerShell7":
    case "windowsPowerShell":
      return "PowerShell";
    case "bash":
      return "Bash";
    case "cmd":
      return "CMD";
    case "wslDefault":
      return "WSL";
  }
}

export function createPane(
  shellKind: ShellKind,
  cwd?: string | null,
  terminalAssetId?: string | null,
): TerminalPaneSnapshot {
  return {
    id: id("pane"),
    shellKind,
    lastKnownCwd: cwd ?? null,
    terminalAssetId: terminalAssetId ?? null,
  };
}

export function createTab(
  shellKind: ShellKind,
  cwd?: string | null,
  terminalAssetId?: string | null,
): TerminalTabSnapshot {
  const pane = createPane(shellKind, cwd, terminalAssetId);
  return {
    id: id("tab"),
    title: shellTabLabel(shellKind),
    customTitle: false,
    color: "none",
    activePaneId: pane.id,
    splitRatio: 50,
    panes: [pane],
  };
}

export function createWorkspace(shellKind: ShellKind): TerminalWorkspaceSnapshot {
  const tab = createTab(shellKind);
  return {
    schemaVersion: WORKSPACE_SCHEMA_VERSION,
    activeTabId: tab.id,
    fileTreeWidth: 520,
    tabs: [tab],
  };
}

export function normalizeWorkspace(
  value: TerminalWorkspaceSnapshot,
  fallbackShell: ShellKind,
): TerminalWorkspaceSnapshot {
  if (value.schemaVersion !== WORKSPACE_SCHEMA_VERSION) {
    return createWorkspace(fallbackShell);
  }
  const tabs = value.tabs.slice(0, 64).map((tab) => {
    const panes = [...tab.panes];
    if (panes.length === 0) panes.push(createPane(fallbackShell));
    const firstPane = panes[0]!;
    const activePaneId = panes.some((pane) => pane.id === tab.activePaneId)
      ? tab.activePaneId
      : firstPane.id;
    const activePane = panes.find((pane) => pane.id === activePaneId) ?? firstPane;
    const customTitle = Boolean(tab.customTitle && tab.title.trim());
    return {
      ...tab,
      title: customTitle ? tab.title.trim().slice(0, 80) : shellTabLabel(activePane.shellKind),
      customTitle,
      splitRatio: clamp(tab.splitRatio, 25, 75),
      panes,
      activePaneId,
    };
  });
  return {
    ...value,
    fileTreeWidth: clamp(value.fileTreeWidth, 360, 720),
    tabs,
    activeTabId:
      tabs.length === 0
        ? ""
        : tabs.some((tab) => tab.id === value.activeTabId)
          ? value.activeTabId
          : tabs[0]!.id,
  };
}

export function reduceWorkspace(
  workspace: TerminalWorkspaceSnapshot,
  action: WorkspaceAction,
): TerminalWorkspaceSnapshot {
  switch (action.type) {
    case "activateTab":
      return workspace.tabs.some((tab) => tab.id === action.tabId)
        ? { ...workspace, activeTabId: action.tabId }
        : workspace;
    case "activatePane":
      return mapTab(workspace, action.tabId, (tab) => {
        const pane = tab.panes.find((item) => item.id === action.paneId);
        if (!pane) return tab;
        return {
          ...tab,
          activePaneId: action.paneId,
          title: tab.customTitle ? tab.title : paneTitle(pane),
        };
      });
    case "addTab": {
      if (workspace.tabs.length >= 64) return workspace;
      const tab = createTab(action.shellKind, action.cwd, action.terminalAssetId);
      tab.panes[0]!.localAssetId = action.localAssetId ?? null;
      if (action.title?.trim()) { tab.title = action.title.trim().slice(0, 80); tab.customTitle = true; }
      return { ...workspace, activeTabId: tab.id, tabs: [...workspace.tabs, tab] };
    }
    case "closeTab": {
      const tabs = workspace.tabs.filter((tab) => tab.id !== action.tabId);
      if (tabs.length === workspace.tabs.length) return workspace;
      if (tabs.length === 0) return { ...workspace, activeTabId: "", tabs: [] };
      const closedIndex = workspace.tabs.findIndex((tab) => tab.id === action.tabId);
      const activeTabId =
        workspace.activeTabId === action.tabId
          ? tabs[Math.min(closedIndex, tabs.length - 1)]!.id
          : workspace.activeTabId;
      return { ...workspace, activeTabId, tabs };
    }
    case "renameTab":
      return mapTab(workspace, action.tabId, (tab) => ({
        ...tab,
        title: action.title.trim().slice(0, 80) || tab.title,
        customTitle: Boolean(action.title.trim()),
      }));
    case "setTabColor":
      return mapTab(workspace, action.tabId, (tab) => ({ ...tab, color: action.color }));
    case "splitTab":
      return mapTab(workspace, action.tabId, (tab) => {
        if (tab.panes.length >= 8) return tab;
        const source = tab.panes.find(p => p.id === (action.sourceId ?? tab.activePaneId));
        if (!source) return tab;
        const pane = createPane(action.shellKind, action.cwd, action.terminalAssetId);
        return {
          ...tab,
          panes: [...tab.panes, { ...pane, localAssetId: source.localAssetId ?? null }],
          splits: [...splitsFor(tab), {
            sourceId: source.id, paneId: pane.id, down: Boolean(action.down), ratio: 50,
          }],
          activePaneId: pane.id,
          title: tab.customTitle ? tab.title : paneTitle(pane),
        };
      });
    case "closePane":
      return mapTab(workspace, action.tabId, (tab) => {
        if (tab.panes.length <= 1) return tab;
        const panes = tab.panes.filter((pane) => pane.id !== action.paneId);
        const activePaneId =
          tab.activePaneId === action.paneId ? panes[0]!.id : tab.activePaneId;
        const activePane = panes.find((pane) => pane.id === activePaneId) ?? panes[0]!;
        return {
          ...tab,
          panes,
          splits: removeSplit(tab, action.paneId),
          activePaneId,
          title: tab.customTitle ? tab.title : paneTitle(activePane),
        };
      });
    case "setSplitRatio":
      return mapTab(workspace, action.tabId, (tab) => ({
        ...tab,
        splitRatio: action.index ? tab.splitRatio : clamp(action.ratio, 25, 75),
        splits: splitsFor(tab).map((split, index) => index === (action.index ?? 0)
          ? { ...split, ratio: clamp(action.ratio, 25, 75) } : split),
      }));
    case "setFileTreeWidth":
      return { ...workspace, fileTreeWidth: clamp(action.width, 360, 720) };
    case "setPaneCwd":
      return {
        ...workspace,
        tabs: workspace.tabs.map((tab) => {
          if (!tab.panes.some((pane) => pane.id === action.paneId)) return tab;
          const panes = tab.panes.map((pane) =>
            pane.id === action.paneId ? { ...pane, lastKnownCwd: action.cwd } : pane,
          );
          if (tab.customTitle) return { ...tab, panes };
          const activePane = panes.find((pane) => pane.id === tab.activePaneId) ?? panes[0];
          if (!activePane) return { ...tab, panes };
          return {
            ...tab,
            panes,
            title: shellTabLabel(activePane.shellKind),
          };
        }),
      };
  }
}

function mapTab(
  workspace: TerminalWorkspaceSnapshot,
  tabId: string,
  update: (tab: TerminalTabSnapshot) => TerminalTabSnapshot,
): TerminalWorkspaceSnapshot {
  return {
    ...workspace,
    tabs: workspace.tabs.map((tab) => (tab.id === tabId ? update(tab) : tab)),
  };
}

function clamp(value: number, minimum: number, maximum: number): number {
  return Math.min(maximum, Math.max(minimum, Math.round(value)));
}

function paneTitle(pane: TerminalPaneSnapshot): string {
  return shellTabLabel(pane.shellKind);
}
