import { describe, expect, it, vi } from "vitest";

import type {
  AiChatMessage,
  AiChatRole,
  AppendAiChatMessageRequest,
} from "../../lib/ipc/bindings";
import { appendTranslationExchange } from "./translation-conversation";

function message(role: AiChatRole, content: string, sequence: number): AiChatMessage {
  return {
    id: `${role}-${sequence}`,
    conversationId: "conversation-1",
    sequence,
    role,
    status: "completed",
    generationKind: "chat",
    content,
    attachments: [],
    webSearch: null,
    usage: {
      inputTokens: null,
      outputTokens: null,
      contextLimit: null,
      trimmedTurns: 0,
    },
    createdAt: "2026-09-02T00:00:00Z",
    updatedAt: "2026-09-02T00:00:00Z",
  };
}

describe("translation conversation", () => {
  it("stores the original message, translates it, and stores the translation as the reply", async () => {
    const events: string[] = [];
    const appendMessage = vi.fn(async (request: AppendAiChatMessageRequest) => {
      events.push(`append:${request.role}`);
      return message(request.role, request.content, request.role === "user" ? 0 : 1);
    });
    const translateText = vi.fn(async () => {
      events.push("translate");
      return {
        provider: "baidu" as const,
        sourceLanguage: "zh",
        targetLanguage: "en",
        translatedText: "Hello",
        latencyMs: 20,
        fallbackUsed: false,
      };
    });

    await appendTranslationExchange(
      { appendMessage, translateText },
      {
        conversationId: "conversation-1",
        provider: "baidu",
        targetLanguage: "en",
        text: "你好",
      },
      (stored) => events.push(`show:${stored.role}`),
    );

    expect(events).toEqual([
      "append:user",
      "show:user",
      "translate",
      "append:assistant",
      "show:assistant",
    ]);
    expect(appendMessage).toHaveBeenLastCalledWith({
      conversationId: "conversation-1",
      role: "assistant",
      content: "Hello",
    });
  });

  it("keeps the original message visible when translation fails", async () => {
    const stored: AiChatMessage[] = [];
    await expect(
      appendTranslationExchange(
        {
          appendMessage: async (request) => message(request.role, request.content, 0),
          translateText: async () => {
            throw new Error("translation failed");
          },
        },
        {
          conversationId: "conversation-1",
          provider: "baidu",
          targetLanguage: "en",
          text: "你好",
        },
        (messageValue) => stored.push(messageValue),
      ),
    ).rejects.toThrow("translation failed");
    expect(stored.map((item) => item.role)).toEqual(["user"]);
  });
});
