import { describe, expect, it } from "vitest";

import {
  messageAnchorId,
  messageHeadingAnchorId,
  userMessageNavigationItems,
} from "./chat-navigation";

describe("chat navigation", () => {
  it("builds anchors that are stable for messages and reply headings", () => {
    expect(messageAnchorId("message/1")).toBe("ai-chat-message-message_2F1");
    expect(messageHeadingAnchorId("message/1", 2)).toBe(
      "ai-chat-message-message_2F1-heading-3",
    );
  });

  it("only includes user messages and compacts markdown labels", () => {
    const items = userMessageNavigationItems([
      { id: "1", role: "assistant", content: "ignored", attachments: [] },
      { id: "2", role: "user", content: "##  修复 **图片**\n缩略图", attachments: [] },
      { id: "3", role: "user", content: "/压缩", attachments: [], contextCompression: true },
    ]);

    expect(items).toEqual([
      { href: "#ai-chat-message-2", title: "修复 图片 缩略图" },
    ]);
  });

  it("uses an attachment fallback and truncates by unicode characters", () => {
    const [attachment, long] = userMessageNavigationItems([
      { id: "a", role: "user", content: "", attachments: [{}, {}] },
      { id: "b", role: "user", content: "这是一段很长的中文消息用于验证导航标题不会无限扩展到聊天正文区域之外", attachments: [] },
    ]);

    expect(attachment?.title).toBe("附件消息（2）");
    expect(Array.from(long?.title ?? "")).toHaveLength(28);
    expect(long?.title.endsWith("…")).toBe(true);
  });
});
