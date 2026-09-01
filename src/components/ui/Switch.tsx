import { Switch as SwitchPrimitive } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "../../lib/cn";

export function Switch({
  className,
  ...props
}: ComponentProps<typeof SwitchPrimitive.Root>) {
  return (
    <SwitchPrimitive.Root
      className={cn("ui-switch", className)}
      data-slot="switch"
      {...props}
    >
      <SwitchPrimitive.Thumb className="ui-switch__thumb" data-slot="switch-thumb" />
    </SwitchPrimitive.Root>
  );
}
