import { clsx } from "clsx";
import { ArrowDown, Ellipsis } from "lucide-react";
import { useCallback, type ComponentProps, type ReactNode } from "react";
import { StickToBottom, useStickToBottomContext } from "use-stick-to-bottom";

export type ConversationProps = ComponentProps<typeof StickToBottom>;

export function Conversation({ className, ...props }: ConversationProps) {
  return (
    <StickToBottom
      className={clsx("ai-element-conversation", className)}
      initial="smooth"
      resize="smooth"
      role="log"
      {...props}
    />
  );
}

export type ConversationContentProps = ComponentProps<typeof StickToBottom.Content>;

export function ConversationContent({ className, ...props }: ConversationContentProps) {
  return (
    <StickToBottom.Content
      className={clsx("ai-element-conversation__content", className)}
      {...props}
    />
  );
}

export type ConversationEmptyStateProps = ComponentProps<"div"> & {
  title?: string;
  description?: string;
  icon?: ReactNode;
};

export function ConversationEmptyState({
  className,
  title = "暂无消息",
  description = "发送一条消息开始对话",
  icon,
  children,
  ...props
}: ConversationEmptyStateProps) {
  return (
    <div className={clsx("ai-element-conversation__empty", className)} {...props}>
      {children ?? (
        <>
          {icon && <div className="ai-element-conversation__empty-icon">{icon}</div>}
          <div>
            <h2>{title}</h2>
            {description && <p>{description}</p>}
          </div>
        </>
      )}
    </div>
  );
}

export type ConversationScrollButtonProps = ComponentProps<"button"> & { "data-agent-running"?: boolean | undefined };

export function ConversationScrollButton({
  className,
  "aria-label": ariaLabel = "滚动到最新消息",
  ...props
}: ConversationScrollButtonProps) {
  const { isAtBottom, scrollToBottom } = useStickToBottomContext();
  const handleScrollToBottom = useCallback(() => {
    scrollToBottom();
  }, [scrollToBottom]);

  if (isAtBottom) return null;

  return (
    <button
      aria-label={ariaLabel}
      className={clsx("ai-element-conversation__scroll-button", className)}
      onClick={handleScrollToBottom}
      type="button"
      {...props}
    >
      {props["data-agent-running"] ? <Ellipsis aria-hidden size={20} /> : <ArrowDown size={16} />}
    </button>
  );
}
