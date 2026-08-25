import { useLayoutEffect, type ReactNode } from "react";
import { CheckCircle2, PanelLeftClose, PanelLeftOpen } from "lucide-react";
import { Outlet, useLocation } from "react-router-dom";

import { useUiStore, type ThemePreference } from "../../stores/ui-store";
import { PrimaryNavigation } from "./PrimaryNavigation";
import { WorkspaceTabs } from "./WorkspaceTabs";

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

function useApplyTheme(): void {
  const theme = useUiStore((state) => state.theme);

  useLayoutEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const applyTheme = () => {
      const nextTheme = resolveTheme(theme, media);
      document.documentElement.dataset.theme = nextTheme;
    };

    applyTheme();
    media.addEventListener("change", applyTheme);

    return () => media.removeEventListener("change", applyTheme);
  }, [theme]);
}

export function AppShell({ renderWorkspaceRoute }: AppShellProps) {
  const location = useLocation();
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
    <div className="app-shell">
      <div className={bodyClassName}>
        {!isSettingsRoute && <PrimaryNavigation layout={navigationLayout} />}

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
          <span className="bottom-status-bar__item status-ready">
            <CheckCircle2 size={13} aria-hidden="true" />
            界面就绪
          </span>
          <span className="bottom-status-bar__item">本地模式</span>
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
