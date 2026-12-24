import { AnimatePresence, motion } from "motion/react";
import { Check, CircleX, Copy } from "lucide-react";
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ComponentPropsWithoutRef,
} from "react";

import { cn } from "../../lib/cn";

export type CopyState = "idle" | "done" | "error";

type CopyButtonProps = Omit<ComponentPropsWithoutRef<"button">, "children"> & {
  text: string | (() => string | Promise<string>);
  idleLabel?: string;
  doneLabel?: string;
  errorLabel?: string;
  resetDelay?: number;
  iconOnly?: boolean;
  animated?: boolean;
  onCopySuccess?: (text: string) => void;
  onCopyError?: (error: Error) => void;
};

const iconMotion = {
  hidden: { opacity: 0, scale: 0.25, filter: "blur(4px)" },
  visible: { opacity: 1, scale: 1, filter: "blur(0px)" },
};

export function CopyButton({
  text,
  idleLabel = "复制",
  doneLabel = "已复制",
  errorLabel = "重试",
  resetDelay = 1_500,
  iconOnly = false,
  animated = true,
  onCopySuccess,
  onCopyError,
  className,
  disabled,
  onClick,
  type = "button",
  ...buttonProps
}: CopyButtonProps) {
  const [state, setState] = useState<CopyState>("idle");
  const resetTimerRef = useRef<number | null>(null);
  const mounted = useRef(false);
  const copyInFlightRef = useRef(false);

  const clearResetTimer = useCallback(() => {
    if (resetTimerRef.current === null) return;
    window.clearTimeout(resetTimerRef.current);
    resetTimerRef.current = null;
  }, []);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearResetTimer();
    };
  }, [clearResetTimer]);

  const scheduleReset = useCallback(() => {
    clearResetTimer();
    resetTimerRef.current = window.setTimeout(() => {
      setState("idle");
      resetTimerRef.current = null;
    }, resetDelay);
  }, [clearResetTimer, resetDelay]);

  const copyToClipboard = useCallback(async () => {
    if (copyInFlightRef.current) return;
    copyInFlightRef.current = true;
    try {
      const value = typeof text === "function" ? await text() : text;
      await navigator.clipboard.writeText(value);
      setState("done");
      onCopySuccess?.(value);
    } catch (reason) {
      const error = reason instanceof Error ? reason : new Error("Clipboard write failed");
      setState("error");
      onCopyError?.(error);
    } finally {
      copyInFlightRef.current = false;
      if (mounted.current) scheduleReset();
    }
  }, [onCopyError, onCopySuccess, scheduleReset, text]);

  const icon = state === "done" ? <Check size={14} /> : state === "error" ? <CircleX size={14} /> : <Copy size={14} />;
  const label = state === "done" ? doneLabel : state === "error" ? errorLabel : idleLabel;

  return (
    <button
      {...buttonProps}
      className={cn(iconOnly ? "icon-button" : "button button--secondary", "copy-button", className)}
      data-copy-state={state}
      disabled={disabled}
      type={type}
      onClick={(event) => {
        onClick?.(event);
        if (!event.defaultPrevented) void copyToClipboard();
      }}
    >
      <span className="copy-button__icon" aria-hidden="true">
        {animated ? <AnimatePresence mode="popLayout" initial={false}>
          <motion.span
            key={state}
            initial={iconMotion.hidden}
            animate={iconMotion.visible}
            exit={iconMotion.hidden}
            transition={{ type: "spring", duration: 0.3, bounce: 0 }}
          >
            {icon}
          </motion.span>
        </AnimatePresence> : icon}
      </span>
      <span className={iconOnly ? "sr-only" : "copy-button__label"} aria-live="polite">{label}</span>
    </button>
  );
}
