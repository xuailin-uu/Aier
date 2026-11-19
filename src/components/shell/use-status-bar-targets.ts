import { useLayoutEffect, useState } from "react";
import { useLocation } from "react-router-dom";

type StatusBarTargets = { left: HTMLElement; right: HTMLElement } | null;

function resolveTargets(): StatusBarTargets {
  if (typeof document === "undefined") return null;
  const left = document.getElementById("bottom-status-bar-left-slot");
  const right = document.getElementById("bottom-status-bar-right-slot");
  return left && right ? { left, right } : null;
}

/** Cached and split pages stay mounted, but only the primary route owns the global status bar. */
export function useStatusBarTargets(workspacePath: string, enabled = true): StatusBarTargets {
  const { pathname } = useLocation();
  const active = enabled && pathname === workspacePath;
  const [targets, setTargets] = useState<StatusBarTargets>(() => active ? resolveTargets() : null);

  useLayoutEffect(() => {
    const next = active ? resolveTargets() : null;
    setTargets(current => current?.left === next?.left && current?.right === next?.right ? current : next);
  }, [active]);

  // Gate during render: waiting for effect cleanup leaves stale portals in the shared slots.
  return active ? targets : null;
}
