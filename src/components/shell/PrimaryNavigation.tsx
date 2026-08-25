import { lazy, Suspense, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronRight, Settings } from "lucide-react";
import { NavLink, useLocation } from "react-router-dom";

import { navigationGroups, workbenchItem } from "../../lib/workspace-navigation";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { useUiStore, type NavigationLayout } from "../../stores/ui-store";
import { ThemeSwitcher } from "./ThemeSwitcher";

const HorizontalNavigation = lazy(() =>
  import("./HorizontalNavigation").then((module) => ({
    default: module.HorizontalNavigation,
  })),
);

type PrimaryNavigationProps = {
  layout: NavigationLayout;
};

export function PrimaryNavigation({ layout }: PrimaryNavigationProps) {
  return layout === "horizontal" ? (
    <Suspense
      fallback={
        <div className="horizontal-navigation horizontal-navigation--loading">
          正在加载功能区…
        </div>
      }
    >
      <HorizontalNavigation />
    </Suspense>
  ) : (
    <VerticalNavigation />
  );
}

function VerticalNavigation() {
  const location = useLocation();
  const queryClient = useQueryClient();
  const sidebarCollapsed = useUiStore((state) => state.sidebarCollapsed);
  const setSidebarCollapsed = useUiStore((state) => state.setSidebarCollapsed);
  const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({
    ai: true,
    files: true,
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
    <aside className={sidebarCollapsed ? "sidebar sidebar--collapsed" : "sidebar"}>
      <nav className="sidebar__navigation" aria-label="主功能">
        <NavLink
          className={({ isActive }) =>
            isActive
              ? "navigation-item navigation-item--workbench is-active"
              : "navigation-item navigation-item--workbench"
          }
          to={workbenchItem.path}
          viewTransition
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
                      viewTransition
                      key={item.path}
                      onFocus={() => void preloadWorkspaceRoute(item.path, queryClient)}
                      onPointerEnter={() => void preloadWorkspaceRoute(item.path, queryClient)}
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
  );
}
