import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import type { AiChatMessage } from "../../lib/ipc/bindings";
import {
  appendCachedMessages,
  emptyMessagePages,
  mapCachedMessages,
  messageQueryKey,
  trimCachedMessagePages,
  upsertCachedMessage,
  type MessagePages,
} from "./message-cache";

function message(id: string, sequence: number, content = id): AiChatMessage {
  return {
    id,
    conversationId: "conversation",
    sequence,
    role: "assistant",
    status: "completed",
    generationKind: "chat",
    contextCompression: false,
    content,
    attachments: [],
    webSearch: null,
    toolCalls: [],
    usage: {
      inputTokens: null,
      outputTokens: null,
      contextLimit: null,
      trimmedTurns: 0,
    },
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
  };
}

describe("AI chat message cache", () => {
  it("appends only new messages to the latest page", () => {
    const client = new QueryClient();
    client.setQueryData<MessagePages>(
      messageQueryKey("conversation"),
      emptyMessagePages([message("one", 0)]),
    );

    appendCachedMessages(client, "conversation", [message("one", 0), message("two", 1)]);

    expect(
      client
        .getQueryData<MessagePages>(messageQueryKey("conversation"))
        ?.pages.flatMap((page) => page.items.map((item) => item.id)),
    ).toEqual(["one", "two"]);
  });

  it("updates and upserts streaming messages without discarding page metadata", () => {
    const client = new QueryClient();
    client.setQueryData<MessagePages>(messageQueryKey("conversation"), {
      pages: [
        { items: [message("old", 0)], nextBeforeSequence: null, hasMore: false },
        { items: [message("latest", 1)], nextBeforeSequence: 1, hasMore: true },
      ],
      pageParams: [0, null],
    });

    mapCachedMessages(client, "conversation", (candidate) =>
      candidate.id === "latest" ? { ...candidate, content: "streaming" } : candidate,
    );
    upsertCachedMessage(client, "conversation", message("new", 2));

    const cached = client.getQueryData<MessagePages>(messageQueryKey("conversation"));
    expect(cached?.pages[1]?.hasMore).toBe(true);
    expect(cached?.pages.flatMap((page) => page.items.map((item) => item.content))).toEqual([
      "old",
      "streaming",
      "new",
    ]);
  });

  it("keeps only the newest bounded pages for inactive conversations", () => {
    const client = new QueryClient();
    client.setQueryData<MessagePages>(messageQueryKey("conversation"), {
      pages: [0, 1, 2].map((sequence) => ({
        items: [message(String(sequence), sequence)],
        nextBeforeSequence: sequence,
        hasMore: sequence > 0,
      })),
      pageParams: [2, 1, null],
    });

    trimCachedMessagePages(client, "conversation", 2);

    const cached = client.getQueryData<MessagePages>(messageQueryKey("conversation"));
    expect(cached?.pages.flatMap((page) => page.items.map((item) => item.id))).toEqual(["1", "2"]);
    expect(cached?.pageParams).toEqual([1, null]);
  });
});
