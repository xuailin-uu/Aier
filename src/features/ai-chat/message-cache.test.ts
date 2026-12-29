import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import type { AiChatMessage } from "../../lib/ipc/bindings";
import {
  appendCachedMessages,
  conversationDisplayOrder,
  emptyMessagePages,
  isAgentChatReply,
  isInterruptedAgentReply,
  mapCachedMessages,
  messageQueryKey,
  stoppedStartState,
  trimCachedMessagePages,
  upsertCachedMessage,
  type MessagePages,
} from "./message-cache";
import { formatProcessingDuration, replyGenerationStart } from "./message-time";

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
  it("切换会话时裁剪历史不延长新鲜期，也不丢弃后台的失效通知", async () => {
    const client = new QueryClient();
    const key = messageQueryKey("conversation");
    const page = { items: [message("one", 0)], nextBeforeSequence: null, hasMore: false };
    client.setQueryData<MessagePages>(key, { pages: [page, page], pageParams: [1, null] }, { updatedAt: 123 });
    await client.invalidateQueries({ queryKey: key });
    trimCachedMessagePages(client, "conversation", 1);
    expect(client.getQueryState(key)).toMatchObject({ dataUpdatedAt: 123, isInvalidated: true });
    expect(client.getQueryData<MessagePages>(key)?.pageParams).toEqual([null]);
    client.clear();
  });

  it("重新生成按原请求区分 Agent 与独立命令，已完成的旧回复不会自动变成继续", () => {
    const reply = message("reply", 2);
    const prompt = { ...message("input", 1, "普通任务"), role: "user" as const };
    expect(isAgentChatReply(reply, prompt)).toBe(true);
    expect(isInterruptedAgentReply(reply, prompt)).toBe(false);
    expect(isAgentChatReply(reply, { ...prompt, content: "/计划模式 安排" })).toBe(false);
    expect(isAgentChatReply({ ...reply, generationKind: "imageGeneration" }, prompt)).toBe(false);
    const search = { ...reply, webSearch: { query: "资料", results: [], status: "completed" as const } };
    expect(isAgentChatReply(search, prompt)).toBe(false);
    expect(isAgentChatReply(search, prompt, true)).toBe(true);
  });

  it("停止时只有确认历史未变才可重新发送原请求，已保存的回复沿用历史", () => {
    const before = message("old", 1);
    const after = { ...message("new", 3), status: "cancelled" as const };
    const page = (items: AiChatMessage[]) => emptyMessagePages(items).pages[0]!;
    expect(stoppedStartState(undefined, page([]))).toBe("unwritten");
    expect(stoppedStartState(before.id, page([before]))).toBe("unwritten");
    expect(stoppedStartState(before.id, page([before, after]))).toBe("saved");
    expect(stoppedStartState(undefined, page([after]), after.id)).toBe("saved");
    expect(stoppedStartState(before.id, page([before]), after.id)).toBe("unverified");
    expect(stoppedStartState(before.id, null)).toBe("unverified");
  });

  it("手动停止和异常中断都能继续，普通失败、独立命令和其他任务不显示继续", () => {
    const failed = { ...message("reply", 1), status: "failed" as const, agentFailureCode: "ai.network_failed" };
    const stopped = { ...failed, status: "cancelled" as const, agentFailureCode: null };
    expect(isInterruptedAgentReply(failed)).toBe(true);
    expect(isInterruptedAgentReply(stopped)).toBe(true);
    expect(isInterruptedAgentReply({ ...failed, agentFailureCode: null })).toBe(false);
    for (const reply of [failed, stopped]) {
      expect(isInterruptedAgentReply({ ...reply, status: "completed" })).toBe(false);
      expect(isInterruptedAgentReply({ ...reply, status: "streaming" })).toBe(false);
      expect(isInterruptedAgentReply({ ...reply, generationKind: "translation" })).toBe(false);
      expect(isInterruptedAgentReply({ ...reply, generationKind: "imageGeneration" })).toBe(false);
      expect(isInterruptedAgentReply({ ...reply, contextCompression: true })).toBe(false);
      for (const request of ["/计划模式 调查", "/代码安全审查"]) {
        expect(isInterruptedAgentReply(reply, { ...message("user", 0, request), role: "user" })).toBe(false);
      }
    }
  });

  it("独立搜索不能继续，引用会话的 Agent 搜索在中途补充后仍可继续", () => {
    const request = { ...message("question", 1, "查资料"), role: "user" as const };
    const linked = { ...request, content: "查资料 Aier://threads/12345678-1234-1234-1234-123456789abc" };
    const steer = { ...request, id: "extra", sequence: 2, content: "检查日期", isSteering: true };
    for (const status of ["failed", "cancelled"] as const) {
      const reply = {
        ...message("reply", 3), status, agentFailureCode: status === "failed" ? "ai.network_failed" : null,
        webSearch: { query: "查资料", status: "completed" as const, results: [] },
      };
      expect(isInterruptedAgentReply(reply, request)).toBe(false);
      expect(isInterruptedAgentReply(reply, request, true)).toBe(true);
      expect(isInterruptedAgentReply({ ...reply, agentFailureCode: null }, request, true)).toBe(true);
      expect(isInterruptedAgentReply(reply, linked)).toBe(true);
      const rows = conversationDisplayOrder(emptyMessagePages([linked, steer, reply]).pages);
      expect(isInterruptedAgentReply(rows.at(-1), rows.at(-2))).toBe(true);
    }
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

  it("旧版重新生成只计算本轮用时，不把中途引导或其他轮次当作起点", () => {
    const regeneratedAt = "2026-01-01T01:00:00Z";
    const prompt = { ...message("prompt", 0), role: "user" as const, createdAt: regeneratedAt, updatedAt: regeneratedAt };
    const reply = { ...message("reply", 1), updatedAt: "2026-01-01T01:00:06Z" };
    const createdAt = replyGenerationStart(reply, prompt);
    expect(formatProcessingDuration({
      createdAt, updatedAt: reply.updatedAt, liveStartedAt: undefined, running: false, now: Date.now(),
    })).toBe("6秒");
    expect(replyGenerationStart(reply, { ...prompt, isSteering: true })).toBe(reply.createdAt);
    expect(replyGenerationStart(reply, { ...prompt, sequence: 2 })).toBe(reply.createdAt);
    expect(replyGenerationStart(reply, { ...prompt, createdAt: "2026-01-01T02:00:00Z" })).toBe(reply.createdAt);
    expect(replyGenerationStart(reply)).toBe(reply.createdAt);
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
