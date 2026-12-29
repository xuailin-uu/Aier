import type { InfiniteData, QueryClient } from "@tanstack/react-query";

import type { AiChatConversation, AiChatMessage, AiChatMessagePage } from "../../lib/ipc/bindings";
import { planModeInput, securityReviewScope } from "./composer-commands";
import { detectThreadReferences } from "./thread-references";

export type MessagePages = InfiniteData<AiChatMessagePage, number | null>;

export function messageQueryKey(conversationId: string) {
  return ["ai", "chat", "messages", conversationId] as const;
}

// A schedule or a detached task may change a conversation while the page
// has no subscriber. A missing row is not proof that the thread was deleted.
export function reconcileMessageCache(
  client: QueryClient,
  previous: AiChatConversation[] | undefined,
  next: AiChatConversation[],
) {
  if (!previous) return;
  for (const old of previous) {
    const current = next.find(row => row.id === old.id);
    if (current?.updatedAt === old.updatedAt && current.messageCount === old.messageCount) continue;
    const queryKey = messageQueryKey(old.id);
    if (client.getQueryState(queryKey)?.fetchStatus === "idle") {
      void client.invalidateQueries({ queryKey });
    }
  }
}

export function isAgentWebSearch(input: string, remoteProject: boolean) {
  return remoteProject || detectThreadReferences(input).length > 0;
}

export function stoppedStartState(previousMessageId: string | undefined, page: AiChatMessagePage | null, assistantMessageId?: string) {
  if (!page || (assistantMessageId && !page.items.some(message => message.id === assistantMessageId))) return "unverified";
  return !assistantMessageId && page.items.at(-1)?.id === previousMessageId ? "unwritten" : "saved";
}

export function isAgentChatReply(reply: AiChatMessage, prompt?: AiChatMessage, remoteProject = false) {
  if (reply.role !== "assistant" || reply.generationKind !== "chat" || reply.contextCompression) return false;
  if (reply.steeringPositions?.length || (prompt?.role === "user" && prompt.isSteering)) return true;
  const input = prompt?.role === "user" ? prompt.content : "";
  if (planModeInput(input) !== null || securityReviewScope(input) !== null) return false;
  return !reply.webSearch || isAgentWebSearch(input, remoteProject);
}

export function isInterruptedAgentReply(reply?: AiChatMessage, prompt?: AiChatMessage, remoteProject = false) {
  if (reply?.status !== "cancelled" && reply?.status !== "failed") return false;
  return isAgentChatReply(reply, prompt, remoteProject) && (reply.status === "cancelled"
    || Boolean(reply.agentFailureCode || reply.toolCalls.length || reply.todos?.length || reply.webSearch
      || reply.steeringPositions?.length || prompt?.isSteering));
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
  let surfaceStart = 0;
  const surfaces = reply.replySurfaces ?? [];
  function fragment(textEnd: number, toolEnd: number, surfaceEnd: number): DisplayMessage {
    const content = reply.content.slice(textStart, textEnd);
    const toolCalls = reply.toolCalls.slice(toolStart, toolEnd).map(call =>
      textStart && call.textOffsetUtf16 !== null
        ? { ...call, textOffsetUtf16: Math.max(0, call.textOffsetUtf16 - textStart) }
        : call);
    const replySurfaces = surfaces.slice(surfaceStart, surfaceEnd).map(item => ({
      ...item,
      textOffsetUtf16: Math.max(0, item.textOffsetUtf16 - textStart),
      toolCount: Math.max(0, item.toolCount - toolStart),
    }));
    textStart = textEnd;
    toolStart = toolEnd;
    surfaceStart = surfaceEnd;
    return { ...reply, sourceReply: reply, content, toolCalls, replySurfaces };
  }

  for (const input of steering) {
    const position = reply.steeringPositions?.find(item => item.sequence === input.sequence);
    if (position) {
      const textEnd = Math.max(textStart, Math.min(position.textOffsetUtf16, reply.content.length));
      const toolEnd = Math.max(toolStart, Math.min(position.toolCount, reply.toolCalls.length));
      const surfaceEnd = Math.max(surfaceStart, Math.min(position.chartCount ?? 0, surfaces.length));
      if (textEnd > textStart || toolEnd > toolStart || surfaceEnd > surfaceStart) {
        rows.push({ ...fragment(textEnd, toolEnd, surfaceEnd), id: `${reply.id}-before-${input.id}`, beforeSteering: true });
      }
    }
    rows.push(input);
  }
  rows.push(fragment(reply.content.length, reply.toolCalls.length, surfaces.length));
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
  const query = queryClient.getQueryCache().find<MessagePages>({
    queryKey: messageQueryKey(conversationId), exact: true,
  });
  const current = query?.state.data;
  if (!query || !current || current.pages.length <= maximumPages) return;
  // Trimming is local housekeeping, not a successful read from the host.
  query.setState({ data: {
    pages: current.pages.slice(-maximumPages),
    pageParams: current.pageParams.slice(-maximumPages),
  } });
}
