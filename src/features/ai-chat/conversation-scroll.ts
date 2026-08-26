import type { StickToBottomContext } from "use-stick-to-bottom";

export type ConversationScrollContext = StickToBottomContext;
type ConversationScrollController = Pick<StickToBottomContext, "scrollToBottom">;

const sentMessageStickDurationMs = 400;

export function keepConversationAtBottomAfterSend(
  context: ConversationScrollController | null,
): void {
  if (!context) return;
  void context.scrollToBottom({
    animation: "instant",
    duration: sentMessageStickDurationMs,
    ignoreEscapes: true,
  });
}
