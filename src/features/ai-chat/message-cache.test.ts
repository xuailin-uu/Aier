import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import type { AgentReplySurface, AiChatMessage } from "../../lib/ipc/bindings";
import { buildAgentExecutionLayout } from "./agent-execution-model";
import {
  appendCachedMessages,
  conversationDisplayOrder,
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
  it("places replySurfaces at the committed stream positions even when a steering input shares the text offset", () => {
    const plot = (id: string): AgentReplySurface => ({
      textOffsetUtf16: 3,
      toolCount: 0,
      surface: {
        version: "1.0",
        createSurface: {
          surfaceId: id,
          catalogId: "urn:tools-desktop:a2ui:charts:v1",
          components: [{ id: "root", component: "Chart", data: { "@path": "/chart" } }],
          dataModel: { chart: { kind: "line", title: id, categories: ["1 月"], series: [{ label: "销量", values: [0] }] } },
        },
      },
    });
    const steer = { ...message("steer", 1), role: "user" as const, isSteering: true };
    const reply = {
      ...message("reply", 2, "先📈再写"),
      replySurfaces: [plot("first"), plot("second")],
      steeringPositions: [{ sequence: 1, textOffsetUtf16: 3, toolCount: 0, chartCount: 1 }],
    };
    const [prefix, update, tail] = conversationDisplayOrder(emptyMessagePages([steer, reply]).pages);
    expect(update?.id).toBe("steer");
    expect(prefix?.replySurfaces?.map(chart => chart.surface.createSurface.surfaceId)).toEqual(["first"]);
    expect(tail?.replySurfaces?.map(chart => [chart.surface.createSurface.surfaceId, chart.textOffsetUtf16])).toEqual([["second", 0]]);
    for (const status of ["streaming", "completed", "cancelled"] as const) {
      const { stages, result } = buildAgentExecutionLayout([], reply.content, status, undefined, [plot("first")]);
      expect(stages[0]).toEqual({ kind: "text", content: "先📈" });
      expect(stages[1]).toMatchObject({ kind: "surface" });
      expect(status === "completed" ? result : stages[2]).toEqual(
        status === "completed" ? "再写" : { kind: "text", content: "再写" },
      );
    }
    const replaced = buildAgentExecutionLayout([], "📈后", "streaming", undefined, [{ ...plot("first"), textOffsetUtf16: 1 }]);
    expect(replaced.stages[1]).toEqual({ kind: "text", content: "📈后" });
  });

  it("keeps live and restored output on the correct side of each steering input across pages", () => {
    const prompt = { ...message("prompt", 0), role: "user" as const };
    const first = { ...prompt, id: "steer", sequence: 1, isSteering: true };
    const second = { ...first, id: "again", sequence: 2 };
    const call = { id: "one", name: "grep", arguments: "{}", status: "completed" as const,
      output: "", textOffsetUtf16: 3, startedAtMs: null, durationMs: null };
    const reply = { ...message("reply", 3, "先🔎继续"), toolCalls: [call, { ...call, id: "two" }],
      steeringPositions: [
        { sequence: 1, textOffsetUtf16: 3, toolCount: 1 },
        { sequence: 2, textOffsetUtf16: 4, toolCount: 2 },
      ] };
    const page = (items: AiChatMessage[]) => emptyMessagePages(items).pages[0]!;
    for (const status of ["streaming", "completed", "failed", "cancelled"] as const) {
      const original = { ...reply, status };
      const rows = conversationDisplayOrder([page([prompt, first]), page([second, original])]);
      expect(rows.map(row => row.content)).toEqual(["prompt", "先🔎", "prompt", "继", "prompt", "续"]);
      expect(rows.map(row => row.id)).toEqual(["prompt", "reply-before-steer", "steer", "reply-before-again", "again", "reply"]);
      expect(rows[1]?.toolCalls.map(tool => [tool.id, tool.textOffsetUtf16])).toEqual([["one", 3]]);
      expect(rows[3]?.toolCalls.map(tool => [tool.id, tool.textOffsetUtf16])).toEqual([["two", 0]]);
      expect(rows.at(-1)?.sourceReply).toBe(original);
    }
    const partial = { ...reply, status: "streaming" as const, content: "先🔎", toolCalls: [call] };
    const live = conversationDisplayOrder([page([prompt, first, second, partial])]);
    expect(live.map(row => row.id)).toEqual(["prompt", "reply-before-steer", "steer", "again", "reply"]);
    expect(live.at(-1)?.content).toBe("");
    expect(conversationDisplayOrder([page([second, reply])]).map(row => row.content))
      .toEqual(["先🔎继", "prompt", "续"]);
  });

  it("keeps unpositioned historical inputs and zero-offset inserts before the reply", () => {
    const prompt = { ...message("prompt", 0), role: "user" as const };
    const legacy = { ...prompt, id: "legacy", sequence: 1, isSteering: true };
    const during = { ...legacy, id: "during", sequence: 2 };
    const reply = { ...message("reply", 3), steeringPositions: [{ sequence: 2, textOffsetUtf16: 0, toolCount: 0 }] };
    const rows = conversationDisplayOrder(emptyMessagePages([prompt, legacy, during, reply]).pages);
    expect(rows.map(row => row.id)).toEqual(["prompt", "legacy", "during", "reply"]);
    expect(rows.at(-1)?.content).toBe("reply");
  });

  it("attaches compression states to the preceding reply across pages and keeps later replies separate", () => {
    const prompt = { ...message("prompt", 0), role: "user" as const };
    const reply = message("reply", 1);
    const command = { ...prompt, id: "compress", sequence: 2, contextCompression: true };
    const completed = { ...message("summary", 3), contextCompression: true };
    const streaming = { ...completed, id: "compress-again", sequence: 5, status: "streaming" as const };
    const nextPrompt = { ...prompt, id: "follow-up", sequence: 6 };
    const nextReply = message("second reply", 7);
    const firstPage = emptyMessagePages([prompt, reply, command]).pages[0]!;
    const secondPage = emptyMessagePages([completed, { ...command, id: "again", sequence: 4 }, streaming]).pages[0]!;

    expect(conversationDisplayOrder([firstPage, secondPage])).toEqual([
      prompt, { ...reply, contextCompressions: [completed, streaming] },
    ]);
    expect(conversationDisplayOrder([secondPage])).toEqual([completed, streaming]);
    const thirdPage = emptyMessagePages([nextPrompt, nextReply]).pages[0]!;
    expect(conversationDisplayOrder([firstPage, secondPage, thirdPage])).toEqual([
      prompt, { ...reply, contextCompressions: [completed, streaming] }, nextPrompt, nextReply,
    ]);
  });

  it("keeps a normal prompt above its completed reply when the live and stored clocks differ", () => {
    const prompt = { ...message("Telegram 提问", 0), role: "user" as const, createdAt: "2026-01-01T00:00:00.051Z" };
    const reply = message("Telegram 回复", 1);
    const queued = { ...prompt, id: "排队后新发", sequence: 2 };
    const nextReply = message("下一轮回复", 3);
    const pages = emptyMessagePages([prompt, reply, queued, nextReply]).pages;
    expect(conversationDisplayOrder(pages)).toEqual([prompt, reply, queued, nextReply]);
  });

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
