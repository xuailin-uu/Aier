import { useLayoutEffect, useState } from "react";
import {
  CheckCircle2,
  ChevronRight,
  PanelLeftClose,
  PanelLeftOpen,
  Settings,
} from "lucide-react";
import { NavLink, Outlet, useLocation } from "react-router-dom";

import { useUiStore, type ThemePreference } from "../../stores/ui-store";
import { navigationGroups, routeLabels, workbenchItem } from "./navigation";
import { ThemeSwitcher } from "./ThemeSwitcher";

type ResolvedTheme = Exclude<ThemePreference, "system">;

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

export function AppShell() {
  const location = useLocation();
  const currentLabel = routeLabels.get(location.pathname) ?? "工作台";
  const isSettingsRoute = location.pathname.startsWith("/settings");
  const sidebarCollapsed = useUiStore((state) => state.sidebarCollapsed);
  const setSidebarCollapsed = useUiStore((state) => state.setSidebarCollapsed);
  useApplyTheme();
  const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({
    ai: true,
    terminal: true,
    system: true,
  });

  const toggleGroup = (groupId: string) => {
    if (sidebarCollapsed) {
      setSidebarCollapsed(false);
      setExpandedGroups((current) => ({ ...current, [groupId]: true }));
      return;
    }

    setExpandedGroups((current) => ({
      ...current,
      [groupId]: !current[groupId],
    }));
  };

  return (
    <div className="app-shell">
      <div className={isSettingsRoute ? "app-body app-body--settings" : "app-body"}>
        {!isSettingsRoute && (
          <aside className={sidebarCollapsed ? "sidebar sidebar--collapsed" : "sidebar"}>
          <nav className="sidebar__navigation" aria-label="主功能">
            <NavLink
              className={({ isActive }) =>
                isActive
                  ? "navigation-item navigation-item--workbench is-active"
                  : "navigation-item navigation-item--workbench"
              }
              to={workbenchItem.path}
              title={sidebarCollapsed ? workbenchItem.label : undefined}
            >
              <workbenchItem.icon size={17} aria-hidden="true" />
              {!sidebarCollapsed && <span>{workbenchItem.label}</span>}
            </NavLink>

            {navigationGroups.map((group) => {
              const isExpanded = Boolean(expandedGroups[group.id]);
              const containsActiveRoute = group.children.some(
                (item) => item.path === location.pathname,
              );

              return (
                <div className="navigation-group" key={group.id}>
                  <button
                    className={
                      containsActiveRoute
                        ? "navigation-item navigation-group__trigger has-active-child"
                        : "navigation-item navigation-group__trigger"
                    }
                    type="button"
                    aria-expanded={!sidebarCollapsed && isExpanded}
                    aria-controls={`navigation-group-${group.id}`}
                    title={sidebarCollapsed ? group.label : undefined}
                    onClick={() => toggleGroup(group.id)}
                  >
                    <group.icon size={17} aria-hidden="true" />
                    {!sidebarCollapsed && (
                      <>
                        <span>{group.label}</span>
                        <ChevronRight
                          className={isExpanded ? "chevron is-expanded" : "chevron"}
                          size={15}
                          aria-hidden="true"
                        />
                      </>
                    )}
                  </button>

                  {!sidebarCollapsed && isExpanded && (
                    <div className="navigation-group__children" id={`navigation-group-${group.id}`}>
                      {group.children.map((item) => (
                        <NavLink
                          className={({ isActive }) =>
                            isActive
                              ? "navigation-item navigation-item--child is-active"
                              : "navigation-item navigation-item--child"
                          }
                          to={item.path}
                          key={item.path}
                        >
                          <item.icon size={15} aria-hidden="true" />
                          <span>{item.label}</span>
                        </NavLink>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </nav>

          <div className="sidebar__footer">
            <NavLink
              className={({ isActive }) =>
                isActive ? "sidebar-action is-active" : "sidebar-action"
              }
              to="/settings"
              aria-label="打开系统自定义设置"
              title={sidebarCollapsed ? "设置" : undefined}
            >
              <Settings size={17} aria-hidden="true" />
              {!sidebarCollapsed && <span>设置</span>}
            </NavLink>
            <ThemeSwitcher />
          </div>
          </aside>
        )}

        <main
          className={isSettingsRoute ? "content-area content-area--settings" : "content-area"}
          tabIndex={-1}
        >
          <Outlet />
        </main>
      </div>

      <footer className="bottom-status-bar" aria-label="应用状态栏">
        {!isSettingsRoute && (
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
        <span className="bottom-status-bar__route">{currentLabel}</span>
      </footer>
    </div>
  );
}
