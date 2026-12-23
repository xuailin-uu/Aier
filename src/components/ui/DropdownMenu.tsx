import { Check, ChevronRight, Circle } from "lucide-react";
import { DropdownMenu as DropdownMenuPrimitive } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "../../lib/cn";

export function DropdownMenu(props: ComponentProps<typeof DropdownMenuPrimitive.Root>) {
  return <DropdownMenuPrimitive.Root data-slot="dropdown-menu" {...props} />;
}

export function DropdownMenuTrigger(props: ComponentProps<typeof DropdownMenuPrimitive.Trigger>) {
  return <DropdownMenuPrimitive.Trigger data-slot="dropdown-menu-trigger" {...props} />;
}

export function DropdownMenuContent({
  className,
  sideOffset = 4,
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.Content>) {
  return (
    <DropdownMenuPrimitive.Portal>
      <DropdownMenuPrimitive.Content
        className={cn(
          "z-[var(--z-popover)] max-h-[var(--radix-dropdown-menu-content-available-height)] min-w-[8rem] overflow-x-hidden overflow-y-auto rounded-md border border-popover-border bg-menu-background p-1 text-menu-foreground [box-shadow:var(--shadow-popover)]",
          className,
        )}
        data-slot="dropdown-menu-content"
        sideOffset={sideOffset}
        {...props}
      />
    </DropdownMenuPrimitive.Portal>
  );
}

export function DropdownMenuGroup(props: ComponentProps<typeof DropdownMenuPrimitive.Group>) {
  return <DropdownMenuPrimitive.Group data-slot="dropdown-menu-group" {...props} />;
}

export function DropdownMenuItem({
  className,
  inset,
  variant = "default",
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.Item> & {
  inset?: boolean;
  variant?: "default" | "destructive" | "warning" | "success";
}) {
  return (
    <DropdownMenuPrimitive.Item
      className={cn(
        "relative flex cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)] data-[inset]:pl-8 data-[variant=destructive]:text-menu-item-destructive-foreground data-[variant=destructive]:hover:bg-menu-item-destructive-hover-background data-[variant=destructive]:hover:text-menu-item-destructive-foreground data-[variant=destructive]:focus:bg-menu-item-destructive-hover-background data-[variant=destructive]:focus:text-menu-item-destructive-foreground data-[variant=destructive]:active:text-menu-item-destructive-foreground data-[variant=warning]:text-menu-item-warning-foreground data-[variant=warning]:hover:text-menu-item-hover-foreground data-[variant=warning]:focus:text-menu-item-hover-foreground data-[variant=success]:text-menu-item-success-foreground data-[variant=success]:hover:text-menu-item-hover-foreground data-[variant=success]:focus:text-menu-item-hover-foreground",
        className,
      )}
      data-inset={inset}
      data-slot="dropdown-menu-item"
      data-variant={variant}
      {...props}
    />
  );
}

export function DropdownMenuCheckboxItem({
  className,
  children,
  checked,
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.CheckboxItem>) {
  return (
    <DropdownMenuPrimitive.CheckboxItem
      className={cn(
        "relative flex cursor-default select-none items-center gap-2 rounded-sm py-1.5 pr-8 pl-2 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)]",
        className,
      )}
      data-slot="dropdown-menu-checkbox-item"
      {...(checked === undefined ? {} : { checked })}
      {...props}
    >
      <span data-slot="menu-item-indicator" className="pointer-events-none absolute right-2 flex size-3.5 items-center justify-center" aria-hidden="true">
        <DropdownMenuPrimitive.ItemIndicator>
          <Check className="size-4" />
        </DropdownMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </DropdownMenuPrimitive.CheckboxItem>
  );
}

export function DropdownMenuRadioGroup(
  props: ComponentProps<typeof DropdownMenuPrimitive.RadioGroup>,
) {
  return <DropdownMenuPrimitive.RadioGroup data-slot="dropdown-menu-radio-group" {...props} />;
}

export function DropdownMenuRadioItem({
  className,
  children,
  indicator = "dot",
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.RadioItem> & {
  indicator?: "dot" | "check";
}) {
  const check = indicator === "check";
  return (
    <DropdownMenuPrimitive.RadioItem
      className={cn(
        "relative flex cursor-default select-none items-center gap-2 rounded-sm py-1.5 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)]",
        check ? "pr-8 pl-2" : "pr-2 pl-8",
        className,
      )}
      data-slot="dropdown-menu-radio-item"
      {...props}
    >
      <span
        data-slot="menu-item-indicator"
        className={cn("pointer-events-none absolute flex size-3.5 items-center justify-center", check ? "right-2" : "left-2")}
        aria-hidden="true"
      >
        <DropdownMenuPrimitive.ItemIndicator>
          {check ? <Check className="size-4" /> : <Circle className="size-2 fill-current" />}
        </DropdownMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </DropdownMenuPrimitive.RadioItem>
  );
}

export function DropdownMenuLabel({
  className,
  inset,
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.Label> & { inset?: boolean }) {
  return (
    <DropdownMenuPrimitive.Label
      className={cn("px-2 py-1.5 text-sm font-medium data-[inset]:pl-8", className)}
      data-inset={inset}
      data-slot="dropdown-menu-label"
      {...props}
    />
  );
}

export function DropdownMenuSeparator({
  className,
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.Separator>) {
  return (
    <DropdownMenuPrimitive.Separator
      className={cn("-mx-1 my-1 h-px bg-border-subtle", className)}
      data-slot="dropdown-menu-separator"
      {...props}
    />
  );
}

export function DropdownMenuSub(props: ComponentProps<typeof DropdownMenuPrimitive.Sub>) {
  return <DropdownMenuPrimitive.Sub data-slot="dropdown-menu-sub" {...props} />;
}

export function DropdownMenuSubTrigger({
  className,
  inset,
  children,
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.SubTrigger> & { inset?: boolean }) {
  return (
    <DropdownMenuPrimitive.SubTrigger
      className={cn(
        "flex cursor-default select-none items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-hidden hover:bg-menu-item-hover-background hover:text-menu-item-hover-foreground focus:bg-menu-item-hover-background focus:text-menu-item-hover-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-[var(--control-disabled-opacity)] data-[inset]:pl-8 data-[state=open]:bg-menu-item-hover-background data-[state=open]:text-menu-item-hover-foreground",
        className,
      )}
      data-inset={inset}
      data-slot="dropdown-menu-sub-trigger"
      {...props}
    >
      {children}
      <ChevronRight className="ml-auto size-4" aria-hidden="true" />
    </DropdownMenuPrimitive.SubTrigger>
  );
}

export function DropdownMenuSubContent({
  className,
  ...props
}: ComponentProps<typeof DropdownMenuPrimitive.SubContent>) {
  return (
    <DropdownMenuPrimitive.Portal>
      <DropdownMenuPrimitive.SubContent
        className={cn(
          "z-[var(--z-popover)] min-w-[8rem] overflow-hidden rounded-md border border-popover-border bg-menu-background p-1 text-menu-foreground [box-shadow:var(--shadow-popover)]",
          className,
        )}
        data-slot="dropdown-menu-sub-content"
        {...props}
      />
    </DropdownMenuPrimitive.Portal>
  );
}
