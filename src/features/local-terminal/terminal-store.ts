import { create } from "zustand";

import type { ShellKind, TerminalWorkspaceSnapshot } from "../../lib/ipc/bindings";
import {
  createWorkspace,
  normalizeWorkspace,
  reduceWorkspace,
  type WorkspaceAction,
} from "./workspace-model";

type TerminalWorkspaceState = {
  hydrated: boolean;
  workspace: TerminalWorkspaceSnapshot;
  hydrate: (workspace: TerminalWorkspaceSnapshot | null, fallbackShell: ShellKind) => void;
  dispatch: (action: WorkspaceAction) => void;
  reset: (fallbackShell: ShellKind) => void;
};

export const useTerminalWorkspaceStore = create<TerminalWorkspaceState>((set) => ({
  hydrated: false,
  workspace: createWorkspace("powerShell7"),
  hydrate: (workspace, fallbackShell) =>
    set((state) => {
      if (state.hydrated) return state;
      return {
        hydrated: true,
        workspace: workspace
          ? normalizeWorkspace(workspace, fallbackShell)
          : createWorkspace(fallbackShell),
      };
    }),
  dispatch: (action) =>
    set((state) => ({ workspace: reduceWorkspace(state.workspace, action) })),
  reset: (fallbackShell) => ({ hydrated: true, workspace: createWorkspace(fallbackShell) }),
}));
