import { listenTrayNavigation } from "../../lib/tray-navigation";
import { useEffect, useLayoutEffect, useState, type ReactNode, useRef, type MouseEvent } from "react";
import { Copy, Minus, PanelLeftClose, PanelLeftOpen, Square, X } from "lucide-react";
import { Outlet, useLocation, useNavigate } from "react-router-dom";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";

import { useUiStore, type ThemePreference } from "../../stores/ui-store";
import { createMcpMarketPreauthentication } from "../../features/ai-settings/preload";
import { PrimaryNavigation } from "./PrimaryNavigation";
import { WorkspaceTabs } from "./WorkspaceTabs";
import { WorkspaceProtectionProvider, useWorkspaceProtection } from "./WorkspaceProtection";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { beginUiNavigation } from "../../lib/ui-performance";
import { unhandledFileDropGuards } from "../../lib/native-drag";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { workspaceTabPath } from "../../lib/workspace-navigation";
import { commands } from "../../lib/ipc/bindings";
import { taskCompletionActivatedEvent, taskCompletionDestination } from "../../lib/task-completion-navigation";
import { ReleaseUpdateControl, useReleaseUpdates } from "../../features/release-updates";
import { useWindowTitlebar } from "./use-window-titlebar";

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

export function useApplyTheme(): ResolvedTheme {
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
  const navigate = useNavigate();
  const navigateToCompletion = useRef<(destination: string) => void>(() => {});
  navigateToCompletion.current = destination => {
    const path = destination.split("?")[0];
    const { split, closeSplit } = useWorkspaceTabsStore.getState();
    const hidden = protection.paths().filter(guarded => guarded !== path && split?.path !== guarded);
    void protection.request(hidden, () => {
      if (split?.path === path) closeSplit();
      navigate(destination);
    }, "navigate");
  };
  useEffect(() => {
    if (!isTauri()) return;
    const stopTray = listenTrayNavigation(destination => navigateToCompletion.current(destination));
    let disposed = false;
    const consume = async () => {
      const result = await commands.takeTaskCompletionActivation();
      if (!disposed && result.status === "ok" && result.data) {
        navigateToCompletion.current(taskCompletionDestination(result.data.target));
      }
    };
    const listener = listen(taskCompletionActivatedEvent, () => { void consume().catch(() => undefined); });
    void listener.then(() => { if (!disposed) return consume(); }).catch(() => undefined);
    return () => {
      stopTray();
      disposed = true;
      void listener.then(unlisten => unlisten()).catch(() => undefined);
    };
  }, []);
  const queryClient = useQueryClient();
  const approvedAnchor = useRef(false);
  function protectLink(event: MouseEvent<HTMLDivElement>) {
    if (event.button !== 0 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const anchor = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>('a[href^="/"]') : null;
    const path = anchor?.getAttribute("href"); if (!anchor || !path) return;
    const splitPath = useWorkspaceTabsStore.getState().split?.path;
    const hidden = protection.paths().filter((guarded) => guarded !== workspaceTabPath(path) && (path.startsWith("/settings") || splitPath !== guarded));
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
  const horizontalNavigation = !isSettingsRoute && navigationLayout === "horizontal";
  const titlebar = useWindowTitlebar(protection.closeReady);
  const showTitlebar = horizontalNavigation || titlebar.integrated;
  const resolvedTheme = useApplyTheme();
  const updates = useReleaseUpdates();

  const bodyClassName = isSettingsRoute
    ? "app-body app-body--settings"
    : navigationLayout === "horizontal"
      ? "app-body app-body--horizontal"
      : "app-body";

  return (
      <div className={showTitlebar ? "app-shell app-shell--top-navigation" : "app-shell"} onClickCapture={protectLink} {...unhandledFileDropGuards}>
        {showTitlebar && (
          <header className="app-titlebar" data-tauri-drag-region={titlebar.integrated || undefined}>
            {horizontalNavigation ? (
              <PrimaryNavigation layout="horizontal" resolvedTheme={resolvedTheme}
                updateButton={updates.desktop && <ReleaseUpdateControl {...updates} className="horizontal-navigation__item horizontal-navigation__tool" />}
                onOpenSettings={() => { void marketPreauthentication.start(); }} />
            ) : (
              <div className="app-titlebar__drag-region" data-tauri-drag-region />
            )}
            {titlebar.integrated && (
              <div className="app-titlebar__controls" role="group" aria-label="窗口控制">
                <button
                  className="icon-button app-titlebar__button"
                  type="button"
                  aria-label="最小化窗口"
                  title="最小化"
                  disabled={titlebar.pending !== null}
                  onClick={() => { void titlebar.act("minimize"); }}
                >
                  <Minus size={14} aria-hidden="true" />
                </button>
                <button
                  className="icon-button app-titlebar__button"
                  type="button"
                  aria-label={titlebar.maximized ? "还原窗口" : "最大化窗口"}
                  title={titlebar.maximized ? "还原" : "最大化"}
                  disabled={titlebar.pending !== null}
                  onClick={() => { void titlebar.act("maximize"); }}
                >
                  {titlebar.maximized ? <Copy size={14} aria-hidden="true" /> : <Square size={14} aria-hidden="true" />}
                </button>
                <button
                  className="icon-button app-titlebar__button app-titlebar__button--close"
                  type="button"
                  aria-label="关闭窗口"
                  title="关闭"
                  disabled={titlebar.pending !== null || !protection.closeReady}
                  onClick={() => { void titlebar.act("close"); }}
                >
                  <X size={16} aria-hidden="true" />
                </button>
              </div>
            )}
          </header>
        )}
        {updates.panel}
        <div className={bodyClassName}>
          {!isSettingsRoute && navigationLayout === "vertical" && (
            <PrimaryNavigation
              layout={navigationLayout}
              resolvedTheme={resolvedTheme}
              updateButton={updates.desktop && <ReleaseUpdateControl {...updates} className="icon-button" />}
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
