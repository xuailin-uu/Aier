/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const toolbarSource = readFileSync(new URL("./ChatMessageToolbar.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("文本对话消息状态", () => {
  it("切换会话或轮次时分别卸载文件变更和待办，避免重复 key 残留旧节点", () => {
    expect(pageSource).toContain('<AgentFileChanges key={`changes:${planMessage.conversationId}:${planMessage.id}`}');
    expect(pageSource).toContain('<AgentTodoProgress key={`todos:${planMessage.conversationId}:${planMessage.id}`}');
  });

  it("以灰色文本提示回复已终止", () => {
    expect(toolbarSource).toContain("本次回复已终止");
    expect(pageSource).not.toContain(">已停止</small>");
    expect(toolbarSource).toContain("ai-chat-message__status--cancelled");
    expect(appStyles).toMatch(
      /\.ai-chat-message__status--cancelled \{\s*color: var\(--muted-foreground\);\s*\}/,
    );
  });

  it("继续以失败状态样式显示生成失败", () => {
    expect(toolbarSource).toContain("messageFailureReason(message.agentFailureCode, message.agentFailureMessage)");
    expect(pageSource).toContain("agentFailureMessage: payload.message");
  });

});
