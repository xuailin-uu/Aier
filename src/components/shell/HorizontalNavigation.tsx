import { useQueryClient } from "@tanstack/react-query";
import { Settings } from "lucide-react";
import { NavLink, useLocation } from "react-router-dom";

import {
  NavigationMenu,
  NavigationMenuContent,
  NavigationMenuItem,
  NavigationMenuLink,
  NavigationMenuList,
  NavigationMenuTrigger,
} from "../ui";
import { navigationGroups } from "../../lib/workspace-navigation";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { ThemeSwitcher } from "./ThemeSwitcher";

export function HorizontalNavigation({ onOpenSettings }: { onOpenSettings: () => void }) {
  const location = useLocation();
  const queryClient = useQueryClient();

  return (
    <header className="horizontal-navigation">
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
            const containsActiveRoute = directPath === location.pathname
              || group.children.some((item) => item.path === location.pathname);

            if (directPath) {
              return (
                <NavigationMenuItem value={group.id} key={group.id}>
                  <NavigationMenuLink asChild>
                    <NavLink
                      className={
                        containsActiveRoute
                          ? "horizontal-navigation__item is-active"
                          : "horizontal-navigation__item"
                      }
                      to={directPath}
                      viewTransition
                      onFocus={() => void preloadWorkspaceRoute(directPath, queryClient)}
                      onPointerEnter={() => void preloadWorkspaceRoute(directPath, queryClient)}
                    >
                      <span className="horizontal-navigation__item-content">
                        <group.icon size={16} aria-hidden="true" />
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
                  className={
                    containsActiveRoute
                      ? "horizontal-navigation__item has-active-child"
                      : "horizontal-navigation__item"
                  }
                >
                  <span className="horizontal-navigation__item-content">
                    <group.icon size={16} aria-hidden="true" />
                    <span>{group.label}</span>
                  </span>
                </NavigationMenuTrigger>
                <NavigationMenuContent className="horizontal-navigation-menu">
                  <div className="horizontal-navigation-menu__body">
                    {group.children.map((item) => (
                      <NavigationMenuLink asChild key={item.path}>
                        <NavLink
                          className={
                            location.pathname === item.path
                              ? "horizontal-navigation-menu__item is-active"
                              : "horizontal-navigation-menu__item"
                          }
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

      <div className="horizontal-navigation__tools">
        <ThemeSwitcher />
        <NavLink
          className={({ isActive }) =>
            isActive
              ? "icon-button horizontal-navigation__settings is-active"
              : "icon-button horizontal-navigation__settings"
          }
          to="/settings"
          aria-label="打开系统自定义设置"
          title="设置"
          onClick={onOpenSettings}
        >
          <Settings size={16} aria-hidden="true" />
        </NavLink>
      </div>
    </header>
  );
}
