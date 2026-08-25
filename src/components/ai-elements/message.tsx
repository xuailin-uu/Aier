import { cjk } from "@streamdown/cjk";
import { code } from "@streamdown/code";
import { math } from "@streamdown/math";
import { mermaid } from "@streamdown/mermaid";
import { clsx } from "clsx";
import { memo, type ComponentProps, type HTMLAttributes } from "react";
import { Streamdown } from "streamdown";
import "streamdown/styles.css";

import { promptStyleRemarkPlugins } from "../markdown/promptMarkdownStyle";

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

export type MessageResponseProps = ComponentProps<typeof Streamdown> & {
  promptStyles?: boolean;
};

const streamdownPlugins = {
  cjk,
  code,
  math,
  mermaid,
} as unknown as NonNullable<ComponentProps<typeof Streamdown>["plugins"]>;
const promptStylePlugins = {
  code,
  math,
  mermaid,
  cjk: {
    ...cjk,
    remarkPluginsAfter: [...cjk.remarkPluginsAfter, ...promptStyleRemarkPlugins],
  },
} as unknown as NonNullable<ComponentProps<typeof Streamdown>["plugins"]>;
const promptStyleAllowedTags = [
  "dataPromptStyle",
  "dataPromptTextColor",
  "dataPromptBackgroundColor",
];

export const MessageResponse = memo(
  ({ allowedTags, className, promptStyles = false, ...props }: MessageResponseProps) => {
    const resolvedAllowedTags = promptStyles
      ? {
          ...allowedTags,
          span: [...new Set([...(allowedTags?.span ?? []), ...promptStyleAllowedTags])],
        }
      : allowedTags;

    return (
      <Streamdown
        className={clsx("ai-element-message__response", className)}
        plugins={promptStyles ? promptStylePlugins : streamdownPlugins}
        {...(resolvedAllowedTags === undefined ? {} : { allowedTags: resolvedAllowedTags })}
        {...props}
      />
    );
  },
  (previous, next) =>
    previous.children === next.children
    && previous.isAnimating === next.isAnimating
    && previous.promptStyles === next.promptStyles,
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
