import { useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { Moon, Settings, Sun } from "lucide-react";
import { NavLink, useLocation } from "react-router-dom";

import {
  NavigationMenu,
  NavigationMenuContent,
  NavigationMenuItem,
  NavigationMenuLink,
  NavigationMenuList,
  NavigationMenuTrigger,
} from "../ui";
import { navigationGroups, workspaceTabPath } from "../../lib/workspace-navigation";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { useUiStore } from "../../stores/ui-store";

export function HorizontalNavigation({ onOpenSettings, resolvedTheme, updateButton }: {
  onOpenSettings: () => void;
  updateButton?: ReactNode;
  resolvedTheme: "light" | "dark";
}) {
  const setTheme = useUiStore(state => state.setTheme);
  const dark = resolvedTheme === "dark";
  const label = dark ? "切换到浅色模式" : "切换到深色模式";
  const queryClient = useQueryClient();
  const activePath = workspaceTabPath(useLocation().pathname);

  return (
    <div className="horizontal-navigation">
      <NavigationMenu
        className="horizontal-navigation__root"
        aria-label="主功能"
        delayDuration={90}
        skipDelayDuration={240}
        viewport={false}
      >
        <NavigationMenuList className="horizontal-navigation__main">
          {navigationGroups.map((group) => {
            const directPath = group.path;

            if (directPath) {
              return (
                <NavigationMenuItem value={group.id} key={group.id}>
                  <NavigationMenuLink asChild>
                    <NavLink
                      className={activePath === directPath ? "horizontal-navigation__item active" : "horizontal-navigation__item"}
                      to={directPath}
                      viewTransition
                      onFocus={() => void preloadWorkspaceRoute(directPath, queryClient)}
                      onPointerEnter={() => void preloadWorkspaceRoute(directPath, queryClient)}
                    >
                      <span className="horizontal-navigation__item-content" data-label={group.label}>
                        <span>{group.label}</span>
                      </span>
                    </NavLink>
                  </NavigationMenuLink>
                </NavigationMenuItem>
              );
            }

            return (
              <NavigationMenuItem value={group.id} key={group.id}>
                <NavigationMenuTrigger
                  showIndicator={false}
                  className="horizontal-navigation__item"
                >
                  <span className="horizontal-navigation__item-content" data-label={group.label}>
                    <span>{group.label}</span>
                  </span>
                </NavigationMenuTrigger>
                <NavigationMenuContent className="horizontal-navigation-menu">
                  <div className="horizontal-navigation-menu__body">
                    {group.children.map((item) => (
                      <NavigationMenuLink asChild key={item.path}>
                        <NavLink
                          className="horizontal-navigation-menu__item"
                          to={item.path}
                          viewTransition
                          onFocus={() => void preloadWorkspaceRoute(item.path, queryClient)}
                          onPointerEnter={() => void preloadWorkspaceRoute(item.path, queryClient)}
                        >
                          <span className="horizontal-navigation-menu__item-content">
                            <item.icon size={15} aria-hidden="true" />
                            <span>{item.label}</span>
                          </span>
                        </NavLink>
                      </NavigationMenuLink>
                    ))}
                  </div>
                </NavigationMenuContent>
              </NavigationMenuItem>
            );
          })}
        </NavigationMenuList>

      </NavigationMenu>

      <div className="horizontal-navigation__drag-region" data-tauri-drag-region />
      <div className="horizontal-navigation__tools">
        {updateButton}
        <button type="button" className="horizontal-navigation__item horizontal-navigation__tool"
          title={label} aria-label={label} onClick={() => setTheme(dark ? "light" : "dark")}>
          {dark ? <Sun size={16} /> : <Moon size={16} />}
        </button>
        <NavLink
          className="horizontal-navigation__item horizontal-navigation__tool"
          to="/settings"
          aria-label="打开系统自定义设置"
          title="设置"
          onClick={onOpenSettings}
        >
          <Settings size={16} aria-hidden="true" />
        </NavLink>
      </div>
    </div>
  );
}
