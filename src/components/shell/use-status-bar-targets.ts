import { useContext, useLayoutEffect, useState } from "react";
import { useLocation } from "react-router-dom";

import { WorkspacePaneContext } from "../../lib/workspace-resources";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";

type StatusBarTargets = { left: HTMLElement; right: HTMLElement } | null;

function resolveTargets(): StatusBarTargets {
  if (typeof document === "undefined") return null;
  const left = document.getElementById("bottom-status-bar-left-slot");
  const right = document.getElementById("bottom-status-bar-right-slot");
  return left && right ? { left, right } : null;
}

/** Only the focused, visible pane may publish into these shared slots. */
export function useStatusBarTargets(workspacePath: string, enabled = true): StatusBarTargets {
  const { pathname } = useLocation();
  const page = useContext(WorkspacePaneContext);
  const focused = useWorkspaceTabsStore(state => state.focusedPane);
  const active = enabled && (page
    ? page.pane === focused && page.path === workspacePath
    : pathname === workspacePath);
  const [targets, setTargets] = useState<StatusBarTargets>(() => active ? resolveTargets() : null);

  useLayoutEffect(() => {
    const next = active ? resolveTargets() : null;
    setTargets(current => current?.left === next?.left && current?.right === next?.right ? current : next);
  }, [active]);

  // Gate during render: waiting for effect cleanup leaves stale portals in the shared slots.
  return active ? targets : null;
}
