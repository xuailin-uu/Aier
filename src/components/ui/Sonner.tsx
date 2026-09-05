import type { CSSProperties } from "react";
import { Toaster as Sonner, toast, type ToasterProps } from "sonner";

import { useUiStore } from "../../stores/ui-store";

const semanticToastStyle = {
  "--normal-bg": "var(--popover)",
  "--normal-border": "var(--popover-border)",
  "--normal-text": "var(--popover-foreground)",
  "--success-bg": "var(--popover)",
  "--success-border": "var(--popover-border)",
  "--success-text": "var(--popover-foreground)",
  "--info-bg": "var(--popover)",
  "--info-border": "var(--popover-border)",
  "--info-text": "var(--popover-foreground)",
  "--warning-bg": "var(--popover)",
  "--warning-border": "var(--popover-border)",
  "--warning-text": "var(--popover-foreground)",
  "--error-bg": "var(--popover)",
  "--error-border": "var(--popover-border)",
  "--error-text": "var(--popover-foreground)",
  "--border-radius": "var(--radius-md)",
  fontFamily: "var(--font-sans)",
} as CSSProperties;

export const severeToastClassName = "app-toast--severe";

const saveSuccessToastId = "app-save-success";

export function showSaveSuccessToast(message: string) {
  return toast.success(message, {
    id: saveSuccessToastId,
    closeButton: false,
    duration: 1_800,
  });
}

export function Toaster({ style, toastOptions, ...props }: ToasterProps) {
  const theme = useUiStore((state) => state.theme);
  const toastClassName = ["app-toast", toastOptions?.className].filter(Boolean).join(" ");

  return (
    <Sonner
      {...props}
      closeButton
      richColors
      className="app-toaster"
      containerAriaLabel="应用通知"
      duration={2_600}
      gap={8}
      mobileOffset={{ top: "15vh", right: "var(--space-3)", left: "var(--space-3)" }}
      offset={{ top: "15vh" }}
      position="top-center"
      style={{ ...semanticToastStyle, ...style }}
      theme={theme}
      toastOptions={{ ...toastOptions, className: toastClassName }}
      visibleToasts={4}
    />
  );
}
