import { describe, expect, it, vi } from "vitest";

import { keepConversationAtBottomAfterSend } from "./conversation-scroll";

describe("AI 会话发送后自动滚动", () => {
  it("在生图占位插入期间保持会话贴底", () => {
    const scrollToBottom = vi.fn(() => true);

    keepConversationAtBottomAfterSend({ scrollToBottom });

    expect(scrollToBottom).toHaveBeenCalledOnce();
    expect(scrollToBottom).toHaveBeenCalledWith({
      animation: "instant",
      duration: 400,
      ignoreEscapes: true,
    });
  });

  it("会话滚动上下文尚未挂载时安全跳过", () => {
    expect(() => keepConversationAtBottomAfterSend(null)).not.toThrow();
  });
});
