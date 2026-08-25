import type { InfiniteData, QueryClient } from "@tanstack/react-query";

import type { AiChatMessage, AiChatMessagePage } from "../../lib/ipc/bindings";

export type MessagePages = InfiniteData<AiChatMessagePage, number | null>;

export function messageQueryKey(conversationId: string) {
  return ["ai", "chat", "messages", conversationId] as const;
}

export function emptyMessagePages(messages: AiChatMessage[] = []): MessagePages {
  return {
    pages: [{ items: messages, nextBeforeSequence: null, hasMore: false }],
    pageParams: [null],
  };
}

export function mapCachedMessages(
  queryClient: QueryClient,
  conversationId: string,
  update: (message: AiChatMessage) => AiChatMessage,
): void {
  queryClient.setQueryData<MessagePages>(messageQueryKey(conversationId), (current) =>
    current
      ? {
          ...current,
          pages: current.pages.map((page) => ({
            ...page,
            items: page.items.map(update),
          })),
        }
      : current,
  );
}

export function appendCachedMessages(
  queryClient: QueryClient,
  conversationId: string,
  messages: readonly AiChatMessage[],
): void {
  if (messages.length === 0) return;
  queryClient.setQueryData<MessagePages>(messageQueryKey(conversationId), (current) => {
    const source = current ?? emptyMessagePages();
    const known = new Set(source.pages.flatMap((page) => page.items.map((message) => message.id)));
    const additions = messages.filter((message) => !known.has(message.id));
    if (additions.length === 0) return source;
    const lastIndex = source.pages.length - 1;
    return {
      ...source,
      pages: source.pages.map((page, index) =>
        index === lastIndex ? { ...page, items: [...page.items, ...additions] } : page,
      ),
    };
  });
}

export function upsertCachedMessage(
  queryClient: QueryClient,
  conversationId: string,
  message: AiChatMessage,
): void {
  queryClient.setQueryData<MessagePages>(messageQueryKey(conversationId), (current) => {
    if (!current) return emptyMessagePages([message]);
    let found = false;
    const pages = current.pages.map((page) => ({
      ...page,
      items: page.items.map((candidate) => {
        if (candidate.id !== message.id) return candidate;
        found = true;
        return message;
      }),
    }));
    if (found) return { ...current, pages };
    const lastIndex = pages.length - 1;
    return {
      ...current,
      pages: pages.map((page, index) =>
        index === lastIndex ? { ...page, items: [...page.items, message] } : page,
      ),
    };
  });
}

export function trimCachedMessagePages(
  queryClient: QueryClient,
  conversationId: string,
  maximumPages: number,
): void {
  queryClient.setQueryData<MessagePages>(messageQueryKey(conversationId), (current) => {
    if (!current || current.pages.length <= maximumPages) return current;
    return {
      pages: current.pages.slice(-maximumPages),
      pageParams: current.pageParams.slice(-maximumPages),
    };
  });
}
