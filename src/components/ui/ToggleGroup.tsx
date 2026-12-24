import { ToggleGroup as ToggleGroupPrimitive } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "../../lib/cn";

export function ToggleGroup({
  className,
  variant = "segmented",
  ...props
}: ComponentProps<typeof ToggleGroupPrimitive.Root> & { variant?: "plain" | "segmented" }) {
  const segmented = variant === "segmented" && props.type === "single" && props.orientation !== "vertical";
  return (
    <ToggleGroupPrimitive.Root
      className={cn("ui-toggle-group", segmented && "ui-segments", className)}
      data-slot="toggle-group"
      {...props}
    />
  );
}

export function ToggleGroupItem({
  className,
  ...props
}: ComponentProps<typeof ToggleGroupPrimitive.Item>) {
  return (
    <ToggleGroupPrimitive.Item
      className={cn("ui-toggle-group__item", className)}
      data-slot="toggle-group-item"
      {...props}
    />
  );
}
