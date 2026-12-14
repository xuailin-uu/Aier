"use client";

import { useEffect, useRef } from "react";
import * as ResizablePrimitive from "react-resizable-panels";

import { cn } from "../../lib/cn";
import { trackLayoutDrag } from "../../lib/layout-drag";

const resizeTarget = { fine: 16, coarse: 24 };

function ResizablePanelGroup({
  className,
  resizeTargetMinimumSize = resizeTarget,
  ...props
}: ResizablePrimitive.GroupProps) {
  return (
    <ResizablePrimitive.Group
      className={cn(
        "flex h-full w-full aria-[orientation=vertical]:flex-col",
        className,
      )}
      data-slot="resizable-panel-group"
      resizeTargetMinimumSize={resizeTargetMinimumSize}
      {...props}
    />
  );
}

function ResizablePanel(props: ResizablePrimitive.PanelProps) {
  return <ResizablePrimitive.Panel data-slot="resizable-panel" {...props} />;
}

function ResizableHandle({
  className,
  disabled,
  onPointerDown,
  ...props
}: ResizablePrimitive.SeparatorProps) {
  const release = useRef<(() => void) | null>(null);
  useEffect(() => () => release.current?.(), []);

  return (
    <ResizablePrimitive.Separator
      className={cn(
        "relative w-px shrink-0 aria-[orientation=horizontal]:h-px aria-[orientation=horizontal]:w-full",
        className,
      )}
      data-slot="resizable-handle"
      data-resize-divider=""
      disabled={disabled}
      onPointerDown={event => {
        onPointerDown?.(event);
        // The primitive prevents the native default in its document capture listener.
        if (disabled || event.currentTarget.getAttribute("aria-disabled") === "true" ||
            !event.isPrimary || event.button !== 0) return;
        release.current?.();
        release.current = trackLayoutDrag(event.currentTarget, event.pointerId);
      }}
      {...props}
    />
  );
}

export { ResizableHandle, ResizablePanel, ResizablePanelGroup };
