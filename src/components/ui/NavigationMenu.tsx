import { ChevronDown } from "lucide-react";
import { NavigationMenu as NavigationMenuPrimitive } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "../../lib/cn";

export function NavigationMenu({
  className,
  children,
  viewport = true,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.Root> & { viewport?: boolean }) {
  return (
    <NavigationMenuPrimitive.Root
      className={cn("group/navigation-menu relative flex max-w-max flex-1 items-center", className)}
      data-slot="navigation-menu"
      data-viewport={viewport}
      {...props}
    >
      {children}
      {viewport && <NavigationMenuViewport />}
    </NavigationMenuPrimitive.Root>
  );
}

export function NavigationMenuList({
  className,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.List>) {
  return (
    <NavigationMenuPrimitive.List
      className={cn("group flex flex-1 list-none items-center gap-1", className)}
      data-slot="navigation-menu-list"
      {...props}
    />
  );
}

export function NavigationMenuItem({
  className,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.Item>) {
  return (
    <NavigationMenuPrimitive.Item
      className={cn("relative", className)}
      data-slot="navigation-menu-item"
      {...props}
    />
  );
}

export function NavigationMenuTrigger({
  className,
  children,
  showIndicator = true,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.Trigger> & { showIndicator?: boolean }) {
  return (
    <NavigationMenuPrimitive.Trigger
      className={cn(
        "group inline-flex h-[var(--control-height)] w-max items-center justify-center rounded-md bg-transparent px-4 py-2 text-sm font-medium outline-hidden transition-[color,box-shadow] hover:bg-accent hover:text-accent-foreground focus:bg-accent focus:text-accent-foreground disabled:pointer-events-none disabled:opacity-[var(--control-disabled-opacity)] data-[state=open]:bg-accent/50 data-[state=open]:text-accent-foreground",
        className,
      )}
      data-slot="navigation-menu-trigger"
      {...props}
    >
      {children}
      {showIndicator && <ChevronDown
        className="relative top-px ml-1 size-3 transition duration-300 group-data-[state=open]:rotate-180"
        aria-hidden="true"
      />}
    </NavigationMenuPrimitive.Trigger>
  );
}

export function NavigationMenuContent({
  className,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.Content>) {
  return (
    <NavigationMenuPrimitive.Content
      className={cn(
        "top-full left-0 z-[var(--z-popover)] w-full rounded-md border border-popover-border bg-menu-background p-2 text-menu-foreground [box-shadow:var(--shadow-popover)] md:absolute md:w-auto",
        className,
      )}
      data-slot="navigation-menu-content"
      {...props}
    />
  );
}

export function NavigationMenuLink({
  className,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.Link>) {
  return (
    <NavigationMenuPrimitive.Link
      className={cn(
        "flex rounded-sm p-2 text-sm outline-hidden transition-colors hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground",
        className,
      )}
      data-slot="navigation-menu-link"
      {...props}
    />
  );
}

function NavigationMenuViewport({
  className,
  ...props
}: ComponentProps<typeof NavigationMenuPrimitive.Viewport>) {
  return (
    <div className="absolute top-full left-0 isolate z-[var(--z-popover)] flex justify-center">
      <NavigationMenuPrimitive.Viewport
        className={cn(
          "relative mt-1.5 h-[var(--radix-navigation-menu-viewport-height)] w-full overflow-hidden rounded-md border border-popover-border bg-menu-background text-menu-foreground [box-shadow:var(--shadow-popover)] md:w-[var(--radix-navigation-menu-viewport-width)]",
          className,
        )}
        data-slot="navigation-menu-viewport"
        {...props}
      />
    </div>
  );
}
