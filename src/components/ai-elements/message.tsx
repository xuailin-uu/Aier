import { cjk } from "@streamdown/cjk";
import { code } from "@streamdown/code";
import { math } from "@streamdown/math";
import { mermaid } from "@streamdown/mermaid";
import { clsx } from "clsx";
import { memo, type ComponentProps, type HTMLAttributes } from "react";
import { Streamdown } from "streamdown";
import "streamdown/styles.css";

export type MessageProps = HTMLAttributes<HTMLDivElement> & {
  from: "user" | "assistant" | "system";
};

export function Message({ className, from, ...props }: MessageProps) {
  return (
    <div
      className={clsx(
        "ai-element-message",
        from === "user" ? "ai-element-message--user" : "ai-element-message--assistant",
        className,
      )}
      data-role={from}
      {...props}
    />
  );
}

export type MessageContentProps = HTMLAttributes<HTMLDivElement>;

export function MessageContent({ className, ...props }: MessageContentProps) {
  return <div className={clsx("ai-element-message__content", className)} {...props} />;
}

export type MessageResponseProps = ComponentProps<typeof Streamdown>;

const streamdownPlugins = { cjk, code, math, mermaid };

export const MessageResponse = memo(
  ({ className, ...props }: MessageResponseProps) => (
    <Streamdown
      className={clsx("ai-element-message__response", className)}
      plugins={streamdownPlugins}
      {...props}
    />
  ),
  (previous, next) =>
    previous.children === next.children && previous.isAnimating === next.isAnimating,
);

MessageResponse.displayName = "MessageResponse";

export type MessageToolbarProps = ComponentProps<"div">;

export function MessageToolbar({ className, ...props }: MessageToolbarProps) {
  return <div className={clsx("ai-element-message__toolbar", className)} {...props} />;
}

export type MessageActionsProps = ComponentProps<"div">;

export function MessageActions({ className, ...props }: MessageActionsProps) {
  return <div className={clsx("ai-element-message__actions", className)} {...props} />;
}

export type MessageActionProps = ComponentProps<"button"> & {
  tooltip?: string;
  label?: string;
};

export function MessageAction({
  className,
  tooltip,
  label,
  type = "button",
  ...props
}: MessageActionProps) {
  return (
    <button
      aria-label={label ?? tooltip}
      className={clsx("ai-element-message__action", className)}
      title={tooltip}
      type={type}
      {...props}
    />
  );
}
