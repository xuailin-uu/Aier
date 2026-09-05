import type { LineNavItem } from "../../components/ai-elements";

type NavigationMessage = {
  attachments: readonly unknown[];
  content: string;
  contextCompression?: boolean;
  id: string;
  role: "user" | "assistant" | "system";
};

const navigationTitleLimit = 28;

function anchorToken(value: string): string {
  return encodeURIComponent(value).replaceAll("%", "_");
}

function plainText(value: string): string {
  return value
    .replace(/[`*_~#>![\]()]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function truncate(value: string, limit: number): string {
  const characters = Array.from(value);
  if (characters.length <= limit) return value;
  return `${characters.slice(0, limit - 1).join("")}…`;
}

export function messageAnchorId(messageId: string): string {
  return `ai-chat-message-${anchorToken(messageId)}`;
}

export function messageHeadingAnchorId(messageId: string, headingIndex: number): string {
  return `${messageAnchorId(messageId)}-heading-${headingIndex + 1}`;
}

export function userMessageNavigationItems(
  messages: readonly NavigationMessage[],
): LineNavItem[] {
  return messages.flatMap((message) => {
    if (message.role !== "user" || message.contextCompression) return [];
    const content = plainText(message.content);
    const fallback = message.attachments.length > 0
      ? `附件消息（${message.attachments.length}）`
      : "未命名消息";
    return [{
      href: `#${messageAnchorId(message.id)}`,
      title: truncate(content || fallback, navigationTitleLimit),
    }];
  });
}
