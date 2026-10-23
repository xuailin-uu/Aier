import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { NavLink, useLocation } from "react-router-dom";

import type { NavigationGroup } from "../../lib/workspace-navigation";
import { preloadWorkspaceRoute } from "../../lib/workspace-preload";
import { Popover, PopoverContent, PopoverTrigger } from "../ui/Popover";
import { SidebarMenuButton } from "../ui/Sidebar";

export function CollapsedNavigationGroup({ group }: { group: NavigationGroup }) {
  const location = useLocation();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const contentRef = useRef<HTMLDivElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const openedByPointer = useRef(false);
  const active = group.children.some((item) => item.path === location.pathname);

  const cancelClose = () => {
    if (closeTimer.current !== null) {
      clearTimeout(closeTimer.current);
      closeTimer.current = null;
    }
  };

  const scheduleClose = () => {
    cancelClose();
    // 留出跨过图标与弹出层间隙的时间；键盘焦点仍在菜单时保持打开。
    closeTimer.current = setTimeout(() => {
      closeTimer.current = null;
      if (!contentRef.current?.contains(document.activeElement)) setOpen(false);
    }, 160);
  };

  useEffect(() => () => {
    if (closeTimer.current !== null) clearTimeout(closeTimer.current);
  }, []);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <SidebarMenuButton
          className="home-sidebar__group-trigger"
          isActive={active}
          aria-label={group.label}
          onPointerEnter={(event) => {
            if (event.pointerType === "touch") return;
            cancelClose();
            openedByPointer.current = true;
            setOpen(true);
          }}
          onPointerLeave={scheduleClose}
          onPointerDown={() => { openedByPointer.current = false; }}
          onKeyDown={(event) => {
            openedByPointer.current = false;
            if (event.key === "ArrowRight") {
              event.preventDefault();
              setOpen(true);
              contentRef.current?.querySelector("a")?.focus();
            }
          }}
        >
          <group.icon size={17} aria-hidden="true" />
        </SidebarMenuButton>
      </PopoverTrigger>
      <PopoverContent
        ref={contentRef}
        className="home-sidebar-flyout"
        aria-label={group.label}
        side="right"
        align="start"
        sideOffset={8}
        collisionPadding={8}
        onPointerEnter={cancelClose}
        onPointerLeave={scheduleClose}
        onFocusCapture={cancelClose}
        onOpenAutoFocus={(event) => {
          if (openedByPointer.current) event.preventDefault();
        }}
        onCloseAutoFocus={(event) => {
          if (openedByPointer.current) event.preventDefault();
        }}
      >
        <nav aria-label={`${group.label}子菜单`}>
          {group.children.map((item) => (
            <NavLink
              key={item.path}
              to={item.path}
              viewTransition
              className="home-sidebar-flyout__link"
              onClick={() => setOpen(false)}
              onFocus={() => void preloadWorkspaceRoute(item.path, queryClient)}
              onPointerEnter={() => void preloadWorkspaceRoute(item.path, queryClient)}
            >
              <item.icon size={15} aria-hidden="true" />
              <span>{item.label}</span>
            </NavLink>
          ))}
        </nav>
      </PopoverContent>
    </Popover>
  );
}
