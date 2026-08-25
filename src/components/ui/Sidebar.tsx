import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useState,
  type ComponentProps,
} from "react";
import { Slot } from "radix-ui";

import { cn } from "../../lib/cn";

type SidebarContextValue = {
  open: boolean;
  setOpen: (open: boolean) => void;
  state: "collapsed" | "expanded";
  toggleSidebar: () => void;
};

const SidebarContext = createContext<SidebarContextValue | null>(null);

type SidebarProviderProps = ComponentProps<"div"> & {
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  open?: boolean;
};

export function SidebarProvider({
  children,
  className,
  defaultOpen = true,
  onOpenChange,
  open: controlledOpen,
  ...props
}: SidebarProviderProps) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(defaultOpen);
  const open = controlledOpen ?? uncontrolledOpen;

  const setOpen = useCallback(
    (nextOpen: boolean) => {
      if (controlledOpen === undefined) {
        setUncontrolledOpen(nextOpen);
      }
      onOpenChange?.(nextOpen);
    },
    [controlledOpen, onOpenChange],
  );

  const value = useMemo<SidebarContextValue>(
    () => ({
      open,
      setOpen,
      state: open ? "expanded" : "collapsed",
      toggleSidebar: () => setOpen(!open),
    }),
    [open, setOpen],
  );

  return (
    <SidebarContext.Provider value={value}>
      <div className={cn("sidebar-provider", className)} data-slot="sidebar-wrapper" {...props}>
        {children}
      </div>
    </SidebarContext.Provider>
  );
}

export function useSidebar(): SidebarContextValue {
  const context = useContext(SidebarContext);
  if (!context) {
    throw new Error("useSidebar 必须在 SidebarProvider 内使用");
  }
  return context;
}

type SidebarProps = ComponentProps<"aside"> & {
  collapsible?: "icon" | "none";
};

export function Sidebar({
  className,
  collapsible = "icon",
  ...props
}: SidebarProps) {
  const { state } = useSidebar();

  return (
    <aside
      className={cn("shadcn-sidebar", className)}
      data-collapsible={state === "collapsed" ? collapsible : ""}
      data-slot="sidebar"
      data-state={state}
      {...props}
    />
  );
}

export function SidebarContent({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      className={cn("shadcn-sidebar__content", className)}
      data-slot="sidebar-content"
      {...props}
    />
  );
}

export function SidebarFooter({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      className={cn("shadcn-sidebar__footer", className)}
      data-slot="sidebar-footer"
      {...props}
    />
  );
}

export function SidebarGroup({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      className={cn("shadcn-sidebar__group", className)}
      data-slot="sidebar-group"
      {...props}
    />
  );
}

export function SidebarGroupContent({ className, ...props }: ComponentProps<"div">) {
  return (
    <div
      className={cn("shadcn-sidebar__group-content", className)}
      data-slot="sidebar-group-content"
      {...props}
    />
  );
}

export function SidebarMenu({ className, ...props }: ComponentProps<"ul">) {
  return (
    <ul
      className={cn("shadcn-sidebar__menu", className)}
      data-slot="sidebar-menu"
      {...props}
    />
  );
}

export function SidebarMenuItem({ className, ...props }: ComponentProps<"li">) {
  return (
    <li
      className={cn("shadcn-sidebar__menu-item", className)}
      data-slot="sidebar-menu-item"
      {...props}
    />
  );
}

type SidebarMenuButtonProps = ComponentProps<"button"> & {
  asChild?: boolean;
  isActive?: boolean;
};

export function SidebarMenuButton({
  asChild = false,
  className,
  isActive = false,
  type,
  ...props
}: SidebarMenuButtonProps) {
  const Component = asChild ? Slot.Root : "button";

  return (
    <Component
      className={cn("shadcn-sidebar__menu-button", className)}
      data-active={isActive}
      data-slot="sidebar-menu-button"
      type={asChild ? undefined : (type ?? "button")}
      {...props}
    />
  );
}

export function SidebarMenuSub({ className, ...props }: ComponentProps<"ul">) {
  return (
    <ul
      className={cn("shadcn-sidebar__menu-sub", className)}
      data-slot="sidebar-menu-sub"
      {...props}
    />
  );
}

export function SidebarMenuSubItem({ className, ...props }: ComponentProps<"li">) {
  return (
    <li
      className={cn("shadcn-sidebar__menu-sub-item", className)}
      data-slot="sidebar-menu-sub-item"
      {...props}
    />
  );
}

type SidebarMenuSubButtonProps = ComponentProps<"a"> & {
  asChild?: boolean;
  isActive?: boolean;
};

export function SidebarMenuSubButton({
  asChild = false,
  className,
  isActive = false,
  ...props
}: SidebarMenuSubButtonProps) {
  const Component = asChild ? Slot.Root : "a";

  return (
    <Component
      className={cn("shadcn-sidebar__menu-sub-button", className)}
      data-active={isActive}
      data-slot="sidebar-menu-sub-button"
      {...props}
    />
  );
}

export type { SidebarContextValue, SidebarProviderProps };
