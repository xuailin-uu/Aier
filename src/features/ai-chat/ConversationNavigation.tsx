import { useEffect, useMemo, useState } from "react";

import {
  LineNav,
  TOCMinimap,
  type TOCItem,
  useActiveAnchor,
} from "../../components/ai-elements";
import type { AiChatMessage } from "../../lib/ipc/bindings";
import {
  messageAnchorId,
  messageHeadingAnchorId,
  userMessageNavigationItems,
} from "./chat-navigation";

type UserMessageLineNavProps = {
  messages: readonly AiChatMessage[];
  scrollRoot: HTMLElement | null;
};

export function UserMessageLineNav({ messages, scrollRoot }: UserMessageLineNavProps) {
  const items = useMemo(() => userMessageNavigationItems(messages), [messages]);
  return (
    <LineNav
      ariaLabel="当前会话的用户消息"
      className="ai-chat-user-line-nav"
      items={items}
      scrollRoot={scrollRoot}
    />
  );
}

type CurrentResponseTocProps = {
  messages: readonly AiChatMessage[];
  scrollRoot: HTMLElement | null;
};

function sameTocItems(current: readonly TOCItem[], next: readonly TOCItem[]): boolean {
  return current.length === next.length && current.every((item, index) => {
    const candidate = next[index];
    return candidate !== undefined &&
      item.depth === candidate.depth &&
      item.title === candidate.title &&
      item.url === candidate.url;
  });
}

export function CurrentResponseToc({ messages, scrollRoot }: CurrentResponseTocProps) {
  const [items, setItems] = useState<TOCItem[]>([]);
  const responseMessages = useMemo(
    () => messages.filter((message) => message.role === "assistant" && !message.contextCompression),
    [messages],
  );
  const responseAnchorIds = useMemo(
    () => responseMessages.map((message) => messageAnchorId(message.id)),
    [responseMessages],
  );
  const activeResponseAnchorId = useActiveAnchor(responseAnchorIds, scrollRoot);
  const messageId = responseMessages.find(
    (message) => messageAnchorId(message.id) === activeResponseAnchorId,
  )?.id ?? null;

  useEffect(() => {
    setItems([]);
    if (!messageId || typeof MutationObserver === "undefined") return;

    let attachFrame = 0;
    let updateFrame = 0;
    let observer: MutationObserver | null = null;

    const updateItems = (messageElement: HTMLElement) => {
      updateFrame = 0;
      const headings = messageElement.querySelectorAll<HTMLElement>("h1,h2,h3,h4,h5,h6");
      const next = Array.from(headings, (heading, index): TOCItem => {
        const id = messageHeadingAnchorId(messageId, index);
        heading.id = id;
        return {
          depth: Number.parseInt(heading.tagName.slice(1), 10),
          title: heading.textContent?.trim() || "未命名标题",
          url: `#${id}`,
        };
      });
      setItems((current) => (sameTocItems(current, next) ? current : next));
    };
    const attach = () => {
      attachFrame = 0;
      const messageElement = document.getElementById(messageAnchorId(messageId));
      if (!messageElement) return;
      const scheduleUpdate = () => {
        if (updateFrame !== 0) return;
        updateFrame = window.requestAnimationFrame(() => updateItems(messageElement));
      };
      updateItems(messageElement);
      observer = new MutationObserver(scheduleUpdate);
      observer.observe(messageElement, { childList: true, characterData: true, subtree: true });
    };

    attachFrame = window.requestAnimationFrame(attach);
    return () => {
      observer?.disconnect();
      if (attachFrame !== 0) window.cancelAnimationFrame(attachFrame);
      if (updateFrame !== 0) window.cancelAnimationFrame(updateFrame);
    };
  }, [messageId]);

  return (
    <TOCMinimap
      ariaLabel="当前回复的目录"
      className="ai-chat-current-response-toc"
      items={items}
      scrollRoot={scrollRoot}
    />
  );
}
