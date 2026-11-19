import { Check, ChevronRight } from "lucide-react";
import { ContextMenu as ContextMenuPrimitive } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "../../lib/cn";

export function ContextMenu(props: ComponentProps<typeof ContextMenuPrimitive.Root>) {
  return <ContextMenuPrimitive.Root data-slot="context-menu" {...props} />;
}

export function ContextMenuTrigger(props: ComponentProps<typeof ContextMenuPrimitive.Trigger>) {
  return <ContextMenuPrimitive.Trigger data-slot="context-menu-trigger" {...props} />;
}

export function ContextMenuContent({
  className,
  ...props
}: ComponentProps<typeof ContextMenuPrimitive.Content>) {
  return (
    <ContextMenuPrimitive.Portal>
      <ContextMenuPrimitive.Content
        className={cn(
          "z-[var(--z-popover)] max-h-[var(--radix-context-menu-content-available-height)] min-w-[8rem] overflow-x-hidden overflow-y-auto rounded-md border border-popover-border bg-menu-background p-1 text-menu-foreground [box-shadow:var(--shadow-popover)]",
          className,
        )}
        data-slot="context-menu-content"
        {...props}
      />
    </ContextMenuPrimitive.Portal>
  );
}

export function ContextMenuItem({
  className,
  inset,
  variant = "default",
  ...props
}: ComponentProps<typeof ContextMenuPrimitive.Item> & {
  inset?: boolean;
  variant?: "default" | "destructive" | "warning" | "success";
}) {
  return (
    <ContextMenuPrimitive.Item
      className={cn(
        "relative flex cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)] data-[inset]:pl-8 data-[variant=destructive]:text-menu-item-destructive-foreground data-[variant=destructive]:hover:bg-menu-item-destructive-hover-background data-[variant=destructive]:hover:text-menu-item-destructive-foreground data-[variant=destructive]:focus:bg-menu-item-destructive-hover-background data-[variant=destructive]:focus:text-menu-item-destructive-foreground data-[variant=warning]:text-menu-item-warning-foreground data-[variant=warning]:hover:text-menu-item-hover-foreground data-[variant=warning]:focus:text-menu-item-hover-foreground data-[variant=success]:text-menu-item-success-foreground data-[variant=success]:hover:text-menu-item-hover-foreground data-[variant=success]:focus:text-menu-item-hover-foreground",
        className,
      )}
      data-inset={inset}
      data-slot="context-menu-item"
      data-variant={variant}
      {...props}
    />
  );
}

export function ContextMenuCheckboxItem({
  className,
  children,
  checked,
  ...props
}: ComponentProps<typeof ContextMenuPrimitive.CheckboxItem>) {
  return (
    <ContextMenuPrimitive.CheckboxItem
      className={cn(
        "relative flex cursor-default select-none items-center gap-2 rounded-sm py-1.5 pr-2 pl-8 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)]",
        className,
      )}
      data-slot="context-menu-checkbox-item"
      {...(checked === undefined ? {} : { checked })}
      {...props}
    >
      <span data-slot="menu-item-indicator" className="pointer-events-none absolute left-2 flex size-3.5 items-center justify-center" aria-hidden="true">
        <ContextMenuPrimitive.ItemIndicator>
          <Check className="size-4" />
        </ContextMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </ContextMenuPrimitive.CheckboxItem>
  );
}

export function ContextMenuSeparator({
  className,
  ...props
}: ComponentProps<typeof ContextMenuPrimitive.Separator>) {
  return (
    <ContextMenuPrimitive.Separator
      className={cn("-mx-1 my-1 h-px bg-border-subtle", className)}
      data-slot="context-menu-separator"
      {...props}
    />
  );
}

export function ContextMenuSub(props: ComponentProps<typeof ContextMenuPrimitive.Sub>) {
  return <ContextMenuPrimitive.Sub data-slot="context-menu-sub" {...props} />;
}

export function ContextMenuSubTrigger({
  className,
  children,
  inset,
  ...props
}: ComponentProps<typeof ContextMenuPrimitive.SubTrigger> & { inset?: boolean }) {
  return (
    <ContextMenuPrimitive.SubTrigger
      className={cn(
        "flex cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)] data-[inset]:pl-8 data-[state=open]:bg-menu-item-hover-background data-[state=open]:text-menu-item-hover-foreground",
        className,
      )}
      data-inset={inset}
      data-slot="context-menu-sub-trigger"
      {...props}
    >
      {children}
      <ChevronRight className="ml-auto size-4" aria-hidden="true" />
    </ContextMenuPrimitive.SubTrigger>
  );
}

export function ContextMenuSubContent({
  className,
  ...props
}: ComponentProps<typeof ContextMenuPrimitive.SubContent>) {
  return (
    <ContextMenuPrimitive.Portal>
      <ContextMenuPrimitive.SubContent
        className={cn(
          "z-[var(--z-popover)] min-w-[8rem] overflow-hidden rounded-md border border-popover-border bg-menu-background p-1 text-menu-foreground [box-shadow:var(--shadow-popover)]",
          className,
        )}
        data-slot="context-menu-sub-content"
        {...props}
      />
    </ContextMenuPrimitive.Portal>
  );
}
