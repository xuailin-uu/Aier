import { useEffect, type ReactNode } from "react";
import { useLocation } from "react-router-dom";
import { useWorkspaceView } from "../../lib/workspace-resources";
import { commitUiRoute } from "../../lib/ui-performance";

// Place inside Suspense: a fallback commit is not a completed feature render.
export function RoutePerformance({ path, children }: { path: string; children: ReactNode }) {
  const location = useLocation();
  useWorkspaceView(path);
  useEffect(() => { if (location.pathname === path) commitUiRoute(path); }, [location.pathname, path]);
  return children;
}
