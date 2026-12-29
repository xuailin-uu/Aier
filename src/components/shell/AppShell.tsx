import { commitTrayRoute, listenTrayNavigation, nativeTrayDestination, navigateTrayRoute, observeTrayActivations, settleTrayRoute } from "../../lib/tray-navigation";
import { useEffect, useLayoutEffect, useState, type ReactNode, useRef, type MouseEvent } from "react";
import { Copy, Minus, PanelLeftClose, PanelLeftOpen, Square, X } from "lucide-react";
import { Outlet, useLocation, useNavigate } from "react-router-dom";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";

import { useUiStore, type ThemePreference } from "../../stores/ui-store";
import { toast } from "sonner";
import { useCollectionLifetime } from "../../features/api-collections/lifetime";
import { activeFilePosition, cancelFilePosition, watchDatabaseTab } from "../../features/database/file-progress";
import { captureError, watchCaptureTab } from "../../features/api-capture/api";
import { createMcpMarketPreauthentication } from "../../features/ai-settings/preload";
import { PrimaryNavigation } from "./PrimaryNavigation";
import { WorkspaceTabs } from "./WorkspaceTabs";
import { useProtectWorkspace, WorkspaceProtectionProvider, useWorkspaceProtection } from "./WorkspaceProtection";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { beginUiNavigation } from "../../lib/ui-performance";
import { unhandledFileDropGuards } from "../../lib/native-drag";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { acquireWorkspaceLease, isWorkspaceResumeReady, unreadWorkspaceGeneration, subscribeWorkspaceResources, windowVisible, WorkspacePaneContext, useCompositionLease, useWindowVisibility } from "../../lib/workspace-resources";
import { workspaceTabPath } from "../../lib/workspace-navigation";
import { commands, events } from "../../lib/ipc/bindings";
import { taskCompletionActivatedEvent } from "../../lib/task-completion-navigation";
import { ReleaseUpdateContext, ReleaseUpdateControl, useReleaseUpdates } from "../../features/release-updates";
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
  const visible = useWindowVisibility();
  const settingsComposition = useCompositionLease();
  const navigate = useNavigate();
  const location = useLocation();
  const acknowledgement = useRef<string | null>(null);
  const navigateToCompletion = useRef<(destination: string, id?: string) => Promise<void>>(async () => {});
  navigateToCompletion.current = async (destination, id) => {
    const path = destination.split("?")[0];
    const { split, closeSplit } = useWorkspaceTabsStore.getState();
    const hidden = protection.paths().filter(guarded => guarded !== path && (destination.startsWith("/settings") || split?.path !== guarded));
    let committed: Promise<void> | undefined;
    await protection.request(hidden, () => {
      if (split?.path === path) closeSplit();
      if (id) {
        committed = navigateTrayRoute(id, destination, () => navigate(destination, { state: { trayActivation: id } }));
      } else navigate(destination);
    }, "navigate");
    // User refusal is a decision too. Do not reopen the same discard prompt.
    await committed;
  };
  useLayoutEffect(() => {
    commitTrayRoute(location.key, location.pathname + location.search);
  }, [location.key, location.pathname, location.search]);
  const busy = protection.busy;
  useEffect(() => {
    if (!isTauri() || !protection.closeReady) return;
    let disposed = false;
    const unsubscribe: Array<() => void> = [];
    const consumer = observeTrayActivations({
      acknowledgement,
      hold: () => acquireWorkspaceLease("", "pending"),
      ready: () => (isWorkspaceResumeReady() || !!unreadWorkspaceGeneration()) && windowVisible() && !busy(),
      async next(id) {
        const result = await commands.takeTrayActivation(id);
        if (result.status === "error") throw result.error;
        return result.data;
      },
      handle(item) {
        if (item.retryRequired) toast.warning("待处理的导航较多，请稍后重新点击未打开的项目。");
        return navigateToCompletion.current(nativeTrayDestination(item.destination), item.id);
      },
      failed: () => toast.error("暂时无法读取导航，请再次点击托盘或通知。"),
    });
    const stop = subscribeWorkspaceResources(consumer.resume);
    const task = listen(taskCompletionActivatedEvent, consumer.wake);
    const tray = events.trayActivated.listen(consumer.wake);
    for (const subscription of [task, tray]) {
      void subscription.then(unlisten => {
        if (disposed) { unlisten(); return; }
        unsubscribe.push(unlisten);
        consumer.wake();
      }).catch(() => { if (!disposed) consumer.wake(); });
    }
    let legacy: (() => void) | undefined;
    const attachLegacy = () => {
      if (legacy || disposed || (!isWorkspaceResumeReady() && !unreadWorkspaceGeneration())) return;
      stopLegacy();
      legacy = listenTrayNavigation(destination => { void navigateToCompletion.current(destination); });
    };
    const stopLegacy = subscribeWorkspaceResources(attachLegacy);
    attachLegacy();
    return () => {
      disposed = true;
      stop();
      stopLegacy();
      legacy?.();
      consumer.dispose();
      settleTrayRoute();
      for (const release of unsubscribe) release();
    };
  }, [protection.closeReady, busy]);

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
  useCollectionLifetime();
  useProtectWorkspace("/database", () => {
    const task = activeFilePosition();
    return task ? {
      description: "数据库文件任务尚未确认结束。关闭会停止在途任务，已执行的操作不会自动撤销。",
      preserveOnNavigate: true,
      databaseFileId: task.taskId,
      discard: () => cancelFilePosition(task),
    } : null;
  });
  useEffect(() => watchDatabaseTab(message => toast.error(message)), []);
  useEffect(() => watchCaptureTab(error => toast.error(captureError(error))), []);
  const [marketPreauthentication] = useState(createMcpMarketPreauthentication);
  useEffect(() => {
    if (!visible) void marketPreauthentication.cancel();
    return () => { void marketPreauthentication.cancel(); };
  }, [marketPreauthentication, visible]);
  useLayoutEffect(() => { beginUiNavigation(location.pathname); }, [location.pathname]);
  const isSettingsRoute = location.pathname.startsWith("/settings");
  const navigationLayout = useUiStore((state) => state.navigationLayout);
  const sidebarCollapsed = useUiStore((state) => state.sidebarCollapsed);
  const setSidebarCollapsed = useUiStore((state) => state.setSidebarCollapsed);
  const horizontalNavigation = !isSettingsRoute && navigationLayout === "horizontal";
  const titlebar = useWindowTitlebar(protection.closeReady);
  const showTitlebar = horizontalNavigation || titlebar.integrated;
  const resolvedTheme = useApplyTheme();
  const theme = useUiStore(state => state.theme);
  useEffect(() => {
    if (!isTauri()) return;
    void commands.syncTrayTheme(theme).catch(() => undefined);
  }, [theme]);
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
                updateButton={updates.desktop && updates.available && <ReleaseUpdateControl {...updates} className="horizontal-navigation__item horizontal-navigation__tool" />}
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
              updateButton={updates.desktop && updates.available && <ReleaseUpdateControl {...updates} className="icon-button" />}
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
                onCompositionStartCapture={() => settingsComposition.start(location.pathname)}
                onCompositionEndCapture={settingsComposition.end}
                tabIndex={-1}
              >
                <WorkspacePaneContext.Provider value={{ path: location.pathname, pane: visible ? "settings" : "retained" }}>
                  <ReleaseUpdateContext.Provider value={updates}><Outlet /></ReleaseUpdateContext.Provider>
                </WorkspacePaneContext.Provider>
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
