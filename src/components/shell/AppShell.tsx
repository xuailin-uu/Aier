import { useEffect, useLayoutEffect, useState, type ReactNode, useRef, type MouseEvent } from "react";
import { PanelLeftClose, PanelLeftOpen } from "lucide-react";
import { Outlet, useLocation } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";

import { useUiStore, type ThemePreference } from "../../stores/ui-store";
import { createMcpMarketPreauthentication } from "../../features/ai-settings/preload";
import { PrimaryNavigation } from "./PrimaryNavigation";
import { WorkspaceTabs } from "./WorkspaceTabs";
import { WorkspaceProtectionProvider, useWorkspaceProtection } from "./WorkspaceProtection";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { beginUiNavigation } from "../../lib/ui-performance";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";

type ResolvedTheme = Exclude<ThemePreference, "system">;

type AppShellProps = {
  renderWorkspaceRoute: (path: string) => ReactNode;
};

function resolveTheme(theme: ThemePreference, media: MediaQueryList): ResolvedTheme {
  if (theme === "system") {
    return media.matches ? "dark" : "light";
  }

  return theme;
}

function useApplyTheme(): ResolvedTheme {
  const theme = useUiStore((state) => state.theme);
  const [resolvedTheme, setResolvedTheme] = useState<ResolvedTheme>(() =>
    resolveTheme(theme, window.matchMedia("(prefers-color-scheme: dark)")),
  );

  useLayoutEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const applyTheme = () => {
      const nextTheme = resolveTheme(theme, media);
      document.documentElement.dataset.theme = nextTheme;
      setResolvedTheme(nextTheme);
    };

    applyTheme();
    media.addEventListener("change", applyTheme);

    return () => media.removeEventListener("change", applyTheme);
  }, [theme]);

  return resolvedTheme;
}

export function AppShell(props: AppShellProps) {
  return <WorkspaceProtectionProvider><ProtectedAppShell {...props} /></WorkspaceProtectionProvider>;
}
function ProtectedAppShell({ renderWorkspaceRoute }: AppShellProps) {
  const protection = useWorkspaceProtection();
  const queryClient = useQueryClient();
  const approvedAnchor = useRef(false);
  function protectLink(event: MouseEvent<HTMLDivElement>) {
    if (event.button !== 0 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const anchor = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>('a[href^="/"]') : null;
    const path = anchor?.getAttribute("href"); if (!anchor || !path) return;
    const splitPath = useWorkspaceTabsStore.getState().split?.path;
    const hidden = protection.paths().filter((guarded) => guarded !== path && (path.startsWith("/settings") || splitPath !== guarded));
    if (approvedAnchor.current || !protection.wouldBlock(hidden, "navigate")) {
      // Start local snapshot reads while the lazy page is loading. The shared
      // preloader coalesces intent and keeps at most two routes in flight.
      if (path === "/system/ports" || path === "/system/network") void preloadWorkspaceRoute(path, queryClient);
      return;
    }
    event.preventDefault(); event.stopPropagation();
    void protection.request(hidden,() => { approvedAnchor.current = true; try { anchor.click(); } finally { approvedAnchor.current = false; } }, "navigate");
  }
  const [marketPreauthentication] = useState(createMcpMarketPreauthentication);
  useEffect(() => () => { void marketPreauthentication.cancel(); }, [marketPreauthentication]);
  const location = useLocation();
  useLayoutEffect(() => { beginUiNavigation(location.pathname); }, [location.pathname]);
  const isSettingsRoute = location.pathname.startsWith("/settings");
  const navigationLayout = useUiStore((state) => state.navigationLayout);
  const sidebarCollapsed = useUiStore((state) => state.sidebarCollapsed);
  const setSidebarCollapsed = useUiStore((state) => state.setSidebarCollapsed);
  useApplyTheme();

  const bodyClassName = isSettingsRoute
    ? "app-body app-body--settings"
    : navigationLayout === "horizontal"
      ? "app-body app-body--horizontal"
      : "app-body";

  return (
      <div className="app-shell" onClickCapture={protectLink}>
        <div className={bodyClassName}>
          {!isSettingsRoute && (
            <PrimaryNavigation
              layout={navigationLayout}
              onOpenSettings={() => { void marketPreauthentication.start(); }}
            />
          )}

          <WorkspaceTabs
            key="workspace"
            hidden={isSettingsRoute}
            renderWorkspaceRoute={renderWorkspaceRoute}
          />

          {isSettingsRoute && (
            <div className="workspace-shell workspace-shell--settings">
              <main
                className="content-area content-area--settings"
                id="workspace-content"
                tabIndex={-1}
              >
                <Outlet />
              </main>
            </div>
          )}
        </div>

        <footer className="bottom-status-bar" aria-label="应用状态栏">
          <div className="bottom-status-bar__group bottom-status-bar__group--left">
            {!isSettingsRoute && navigationLayout === "vertical" && (
              <button
                className="icon-button bottom-status-bar__toggle"
                type="button"
                aria-label={sidebarCollapsed ? "展开功能区" : "折叠功能区"}
                title={sidebarCollapsed ? "展开功能区" : "折叠功能区"}
                onClick={() => setSidebarCollapsed(!sidebarCollapsed)}
              >
                {sidebarCollapsed ? (
                  <PanelLeftOpen size={16} aria-hidden="true" />
                ) : (
                  <PanelLeftClose size={16} aria-hidden="true" />
                )}
              </button>
            )}
            <div
              className="bottom-status-bar__slot bottom-status-bar__slot--left"
              id="bottom-status-bar-left-slot"
            />
          </div>
          <div
            className="bottom-status-bar__group bottom-status-bar__group--right"
            id="bottom-status-bar-right-slot"
          />
        </footer>
      </div>
  );
}
