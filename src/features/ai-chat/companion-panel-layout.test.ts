/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const panelSource = readFileSync(new URL("./AiChatCompanionPanel.tsx", import.meta.url), "utf8");
const transientChatSource = readFileSync(
  new URL("./AiTransientSideChat.tsx", import.meta.url),
  "utf8",
);
const transientBackendSource = readFileSync(
  new URL("../../../src-tauri/src/modules/ai/transient_chat.rs", import.meta.url),
  "utf8",
);
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("文本对话辅助面板布局", () => {
  it("让浏览器标签内容和 iframe 填满剩余区域", () => {
    expect(appCss).toMatch(
      /\.ai-chat-companion__tab-content\s*\{[^}]*position: absolute;[^}]*inset: 0;/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-browser__viewport iframe\s*\{[^}]*position: absolute;[^}]*inset: 0;/s,
    );
  });

  it("让新增按钮紧跟标签列表并由标签栏限制溢出", () => {
    const listEnd = panelSource.indexOf("</Tabs.List>");
    const addMenu = panelSource.indexOf("<DropdownMenu>", listEnd);
    expect(listEnd).toBeGreaterThan(0);
    expect(addMenu).toBeGreaterThan(listEnd);
    expect(appCss).toMatch(
      /\.ai-chat-companion__tab-list\s*\{[^}]*flex: 0 1 auto;[^}]*overflow-x: auto;[^}]*overflow-y: hidden;/s,
    );
  });

  it("侧边聊天使用独立内存输入面板并继续用 XMarkdown 渲染", () => {
    expect(pageSource.match(/className="ai-chat-composer"/g)).toHaveLength(1);
    expect(pageSource).toContain('{renderComposer("primary")}');
    expect(panelSource).toContain("<AiTransientSideChat");
    expect(transientChatSource).toContain('className="ai-chat-composer"');
    expect(transientChatSource).toContain("<MessageResponse");
    expect(transientChatSource).toContain("commands.startAiTransientChat");
    expect(transientChatSource).not.toContain("createAiChatConversation");
    expect(transientChatSource).not.toContain("ai-chat-side-chat__header");
  });

  it("临时侧聊默认空白且后端不依赖持久化存储", () => {
    expect(transientChatSource).toContain("useState<TransientMessage[]>([])");
    expect(transientChatSource).not.toMatch(/localStorage|sessionStorage|zustand/);
    expect(transientBackendSource).toContain("TaskRegistry");
    expect(transientBackendSource).not.toMatch(/sqlx|Persistence/);
  });
});
