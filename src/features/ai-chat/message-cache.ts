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

// Display fragments share one stored reply. Actions on the final fragment use its full source.
type DisplayMessage = AiChatMessage & {
  sourceReply?: AiChatMessage;
  beforeSteering?: boolean;
  contextCompressions?: AiChatMessage[];
};

function interleaveSteering(reply: AiChatMessage, steering: AiChatMessage[]): DisplayMessage[] {
  const rows: DisplayMessage[] = [];
  let textStart = 0;
  let toolStart = 0;
  let chartStart = 0;
  const replyCharts = reply.replySurfaces ?? [];
  function fragment(textEnd: number, toolEnd: number, chartEnd: number): DisplayMessage {
    const content = reply.content.slice(textStart, textEnd);
    const toolCalls = reply.toolCalls.slice(toolStart, toolEnd).map(call =>
      textStart && call.textOffsetUtf16 !== null
        ? { ...call, textOffsetUtf16: Math.max(0, call.textOffsetUtf16 - textStart) }
        : call);
    const replySurfaces = replyCharts.slice(chartStart, chartEnd).map(chart => ({
      ...chart,
      textOffsetUtf16: Math.max(0, chart.textOffsetUtf16 - textStart),
      toolCount: Math.max(0, chart.toolCount - toolStart),
    }));
    textStart = textEnd;
    toolStart = toolEnd;
    chartStart = chartEnd;
    return { ...reply, sourceReply: reply, content, toolCalls, ...(reply.replySurfaces && { replySurfaces }) };
  }

  for (const input of steering) {
    const position = reply.steeringPositions?.find(item => item.sequence === input.sequence);
    if (position) {
      const textEnd = Math.max(textStart, Math.min(position.textOffsetUtf16, reply.content.length));
      const toolEnd = Math.max(toolStart, Math.min(position.toolCount, reply.toolCalls.length));
      const chartEnd = Math.max(chartStart, Math.min(position.chartCount ?? 0, replyCharts.length));
      if (textEnd > textStart || toolEnd > toolStart || chartEnd > chartStart) {
        rows.push({ ...fragment(textEnd, toolEnd, chartEnd), id: `${reply.id}-before-${input.id}`, beforeSteering: true });
      }
    }
    rows.push(input);
  }
  rows.push(fragment(reply.content.length, reply.toolCalls.length, replyCharts.length));
  return rows;
}

// Storage order keeps all user inputs before their reply. Only the view splits a reply.
export function conversationDisplayOrder(pages: readonly AiChatMessagePage[]): DisplayMessage[] {
  const messages = pages.flatMap(page => page.items).sort((a, b) => a.sequence - b.sequence);
  const visible: DisplayMessage[] = [];
  const steering: AiChatMessage[] = [];
  let lastReplyIndex = -1;
  for (const message of messages) {
    if (message.contextCompression) {
      if (message.role !== "assistant") continue;
      const reply = visible[lastReplyIndex];
      if (!reply) {
        visible.push(message);
      } else if (reply.contextCompressions) {
        reply.contextCompressions.push(message);
      } else {
        visible[lastReplyIndex] = { ...reply, contextCompressions: [message] };
      }
      continue;
    }
    if (message.role === "user" && message.isSteering) {
      steering.push(message);
    } else if (message.role === "assistant" && steering.length) {
      visible.push(...interleaveSteering(message, steering));
      steering.length = 0;
    } else {
      visible.push(...steering, message);
      steering.length = 0;
    }
    if (message.role === "assistant") lastReplyIndex = visible.length - 1;
  }
  return visible.concat(steering);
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
