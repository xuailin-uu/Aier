import { lazy, Suspense, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  ChevronRight,
  ChevronsUpDown,
  Info,
  MessageSquareText,
  Palette,
  Settings,
} from "lucide-react";
import { NavLink, useLocation } from "react-router-dom";

import { navigationGroups, workspaceTabPath } from "../../lib/workspace-navigation";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { useUiStore, type NavigationLayout } from "../../stores/ui-store";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "../ui/DropdownMenu";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSub,
  SidebarMenuSubButton,
  SidebarMenuSubItem,
  SidebarProvider,
} from "../ui/Sidebar";
import { ThemeSwitcher } from "./ThemeSwitcher";
import { CollapsedNavigationGroup } from "./CollapsedNavigationGroup";

const HorizontalNavigation = lazy(() =>
  import("./HorizontalNavigation").then((module) => ({
    default: module.HorizontalNavigation,
  })),
);

type PrimaryNavigationProps = {
  layout: NavigationLayout;
  resolvedTheme: "light" | "dark";
  onOpenSettings: () => void;
  updateButton?: ReactNode;
};

export function PrimaryNavigation({ layout, onOpenSettings, resolvedTheme, updateButton }: PrimaryNavigationProps) {
  return layout === "horizontal" ? (
    <Suspense
      fallback={
        <div className="horizontal-navigation horizontal-navigation--loading">
          正在加载功能区…
        </div>
      }
    >
      <HorizontalNavigation resolvedTheme={resolvedTheme} onOpenSettings={onOpenSettings} updateButton={updateButton} />
    </Suspense>
  ) : (
    <VerticalNavigation onOpenSettings={onOpenSettings} updateButton={updateButton} />
  );
}

function VerticalNavigation({ onOpenSettings, updateButton }: { onOpenSettings: () => void; updateButton?: ReactNode }) {
  const location = useLocation();
  const queryClient = useQueryClient();
  const sidebarCollapsed = useUiStore((state) => state.sidebarCollapsed);
  const setSidebarCollapsed = useUiStore((state) => state.setSidebarCollapsed);
  const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({
    ai: true,
    files: true,
  });

  const toggleGroup = (groupId: string) => {
    setExpandedGroups((current) => ({
      ...current,
      [groupId]: !current[groupId],
    }));
  };

  return (
    <SidebarProvider
      open={!sidebarCollapsed}
      onOpenChange={(open) => setSidebarCollapsed(!open)}
    >
      <Sidebar className="home-sidebar" collapsible="icon">
        <SidebarContent>
          <SidebarGroup>
            <SidebarGroupContent>
              <nav aria-label="主功能">
                <SidebarMenu>
                  {navigationGroups.map((group) => {
                    const isExpanded = Boolean(expandedGroups[group.id]);
                    const directPath = group.path;
                    const containsActiveRoute = directPath === workspaceTabPath(location.pathname)
                      || group.children.some((item) => item.path === location.pathname);

                    if (directPath) {
                      return (
                        <SidebarMenuItem key={group.id}>
                          <SidebarMenuButton
                            asChild
                            className="home-sidebar__group-trigger"
                            isActive={containsActiveRoute}
                            title={sidebarCollapsed ? group.label : undefined}
                          >
                            <NavLink
                              to={directPath}
                              aria-label={group.label}
                              viewTransition
                              onFocus={() =>
                                void preloadWorkspaceRoute(directPath, queryClient)
                              }
                              onPointerEnter={() =>
                                void preloadWorkspaceRoute(directPath, queryClient)
                              }
                            >
                              <group.icon size={17} aria-hidden="true" />
                              {!sidebarCollapsed && <span>{group.label}</span>}
                            </NavLink>
                          </SidebarMenuButton>
                        </SidebarMenuItem>
                      );
                    }

                    if (sidebarCollapsed) {
                      return (
                        <SidebarMenuItem key={group.id}>
                          <CollapsedNavigationGroup group={group} />
                        </SidebarMenuItem>
                      );
                    }

                    return (
                      <SidebarMenuItem key={group.id}>
                        <SidebarMenuButton
                          className="home-sidebar__group-trigger"
                          isActive={containsActiveRoute}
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
                        </SidebarMenuButton>

                        {!sidebarCollapsed && isExpanded && (
                          <SidebarMenuSub id={`navigation-group-${group.id}`}>
                            {group.children.map((item) => (
                              <SidebarMenuSubItem key={item.path}>
                                <SidebarMenuSubButton
                                  asChild
                                  isActive={item.path === location.pathname}
                                >
                                  <NavLink
                                    to={item.path}
                                    viewTransition
                                    onFocus={() =>
                                      void preloadWorkspaceRoute(item.path, queryClient)
                                    }
                                    onPointerEnter={() =>
                                      void preloadWorkspaceRoute(item.path, queryClient)
                                    }
                                  >
                                    <item.icon size={15} aria-hidden="true" />
                                    <span>{item.label}</span>
                                  </NavLink>
                                </SidebarMenuSubButton>
                              </SidebarMenuSubItem>
                            ))}
                          </SidebarMenuSub>
                        )}
                      </SidebarMenuItem>
                    );
                  })}
                </SidebarMenu>
              </nav>
            </SidebarGroupContent>
          </SidebarGroup>
        </SidebarContent>

        <SidebarFooter>
          <SidebarMenu>
            {sidebarCollapsed && updateButton && <SidebarMenuItem>{updateButton}</SidebarMenuItem>}
            <SidebarMenuItem className="home-sidebar__settings-item">
              <SidebarMenuButton
                asChild
                isActive={location.pathname.startsWith("/settings")}
                title={sidebarCollapsed ? "设置" : undefined}
              >
                <NavLink to="/settings" aria-label="打开系统自定义设置" onClick={onOpenSettings}>
                  <Settings size={17} aria-hidden="true" />
                  {!sidebarCollapsed && <span>设置</span>}
                </NavLink>
              </SidebarMenuButton>
              {!sidebarCollapsed && (
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <button
                      className="home-sidebar__footer-menu-trigger"
                      type="button"
                      aria-label="打开更多菜单"
                      title="更多"
                    >
                      <ChevronsUpDown size={16} aria-hidden="true" />
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent
                    className="home-sidebar__footer-menu"
                    side="top"
                    align="end"
                    sideOffset={8}
                    collisionPadding={4}
                  >
                    <div className="home-sidebar__theme-row">
                      <span className="home-sidebar__theme-label">
                        <Palette size={16} aria-hidden="true" />
                        <span>主题样式</span>
                      </span>
                      {updateButton}
                      <ThemeSwitcher />
                    </div>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onSelect={(event) => event.preventDefault()}>
                      <Info size={16} aria-hidden="true" />
                      <span>关于我们</span>
                    </DropdownMenuItem>
                    <DropdownMenuItem onSelect={(event) => event.preventDefault()}>
                      <MessageSquareText size={16} aria-hidden="true" />
                      <span>我要反馈</span>
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              )}
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarFooter>
      </Sidebar>
    </SidebarProvider>
  );
}
