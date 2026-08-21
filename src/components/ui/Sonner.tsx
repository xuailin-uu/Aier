import type { CSSProperties } from "react";
import { Toaster as Sonner, type ToasterProps } from "sonner";

import { useUiStore } from "../../stores/ui-store";

const semanticToastStyle = {
  "--normal-bg": "var(--popover)",
  "--normal-border": "var(--popover-border)",
  "--normal-text": "var(--popover-foreground)",
  "--success-bg": "color-mix(in oklab, var(--success) 12%, var(--popover))",
  "--success-border": "color-mix(in oklab, var(--success) 34%, var(--popover-border))",
  "--success-text": "var(--success)",
  "--warning-bg": "color-mix(in oklab, var(--warning) 12%, var(--popover))",
  "--warning-border": "color-mix(in oklab, var(--warning) 34%, var(--popover-border))",
  "--warning-text": "var(--warning)",
  "--error-bg": "color-mix(in oklab, var(--destructive) 12%, var(--popover))",
  "--error-border": "color-mix(in oklab, var(--destructive) 34%, var(--popover-border))",
  "--error-text": "var(--destructive)",
  "--border-radius": "var(--radius-md)",
  fontFamily: "var(--font-sans)",
} as CSSProperties;

export function Toaster({ style, ...props }: ToasterProps) {
  const theme = useUiStore((state) => state.theme);

  return (
    <Sonner
      closeButton
      richColors
      className="app-toaster"
      containerAriaLabel="应用通知"
      duration={2_600}
      gap={8}
      mobileOffset={{ right: "var(--space-3)", bottom: "calc(var(--statusbar-height) + var(--space-3))", left: "var(--space-3)" }}
      offset={{ right: "var(--space-4)", bottom: "calc(var(--statusbar-height) + var(--space-4))" }}
      position="bottom-right"
      style={{ ...semanticToastStyle, ...style }}
      theme={theme}
      visibleToasts={4}
      {...props}
    />
  );
}
