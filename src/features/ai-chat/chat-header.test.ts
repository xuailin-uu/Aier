/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("文本对话顶部标题", () => {
  it("不再显示供应商、模型名称及其图标", () => {
    expect(pageSource).not.toContain("ai-chat-main__model-name");
    expect(pageSource).not.toContain("<AiIconName");
    expect(pageSource).not.toContain("尚未选择模型");
    expect(appStyles).not.toContain(".ai-chat-main__model-name");
  });

  it("统一会话顶部不显示模式切换", () => {
    expect(pageSource).not.toContain("chat-mode-switch");
    expect(pageSource).not.toContain("setAiChatConversationMode(");
  });
});
