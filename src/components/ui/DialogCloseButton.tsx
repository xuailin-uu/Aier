import { X } from "lucide-react";
import { Dialog } from "radix-ui";
import type { ComponentPropsWithoutRef } from "react";

import { cn } from "../../lib/cn";

type DialogCloseButtonProps = Pick<ComponentPropsWithoutRef<typeof Dialog.Close>, "disabled" | "title" | "className"> & {
  "aria-label": string;
};

export function DialogCloseButton({ className, ...props }: DialogCloseButtonProps) {
  return (
    <Dialog.Close {...props} className={cn("icon-button", className)}>
      <X size={16} aria-hidden="true" />
    </Dialog.Close>
  );
}
