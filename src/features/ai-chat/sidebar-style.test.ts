/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("AI 会话侧栏操作样式", () => {
  it("为浅色模式会话列表使用指定的面板背景", () => {
    expect(tokensCss).toContain("--conversation-list-background: #f6f6f6;");
    expect(appCss).toContain("background:var(--conversation-list-background);");
  });

  it("为浅色模式历史会话选中项使用指定背景", () => {
    expect(tokensCss).toContain("--conversation-list-selected: #e9eaea;");
    expect(appCss).toContain("background:var(--conversation-list-selected);");
  });

  it("为浅色模式会话项移入状态使用指定背景", () => {
    expect(tokensCss).toContain("--conversation-list-item-hover: #eeeeee;");
    expect(appCss).toContain(
      ".ai-chat-conversation-row:hover,.ai-chat-conversation-row:focus-within { background:var(--conversation-list-item-hover); }",
    );
  });

  it("为折叠态顶部按钮和展开态折叠按钮应用指定的浅色移入背景", () => {
    expect(tokensCss).toContain("--conversation-list-panel-action-hover: #e8ebf1;");
    expect(appCss).toContain(
      ".ai-chat-sidebar__collapsed-actions > .icon-button:hover:not(:disabled) { background:var(--conversation-list-panel-action-hover); }",
    );
    expect(appCss).toContain(
      ".ai-chat-sidebar__header > .icon-button:hover:not(:disabled) { background:var(--conversation-list-panel-action-hover); }",
    );
  });

  it("分组项更多按钮使用灰色图标且移入时仅将图标变为黑色", () => {
    expect(tokensCss).toContain("--conversation-list-more-foreground: var(--sidebar-muted);");
    expect(tokensCss).toContain("--conversation-list-more-hover-foreground: #000000;");
    expect(appCss).toContain("color:var(--conversation-list-more-foreground); background:transparent;");
    expect(appCss).toContain(
      '.ai-chat-row-more:hover { color:var(--conversation-list-more-hover-foreground); background:transparent; }',
    );
  });

  it("创建分组按钮移入时保持透明背景", () => {
    expect(appCss).toContain(".ai-chat-groups-heading > .icon-button:hover { background:transparent; }");
  });

  it("深色模式使用主题表面色", () => {
    expect(tokensCss).toContain("--conversation-list-item-hover: var(--muted);");
    expect(tokensCss).toContain("--conversation-list-panel-action-hover: var(--muted);");
    expect(tokensCss).toContain("--conversation-list-more-hover-foreground: var(--foreground);");
  });
});
