/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("AI 会话侧栏操作样式", () => {
  it("为折叠态顶部按钮和展开态折叠按钮应用指定的浅色移入背景", () => {
    expect(tokensCss).toContain("--conversation-list-panel-action-hover: #e8ebf1;");
    expect(appCss).toContain(
      ".ai-chat-sidebar__collapsed-actions > .icon-button:hover:not(:disabled) { background:var(--conversation-list-panel-action-hover); }",
    );
    expect(appCss).toContain(
      ".ai-chat-sidebar__header > .icon-button:hover:not(:disabled) { background:var(--conversation-list-panel-action-hover); }",
    );
  });

  it("深色模式使用主题表面色", () => {
    expect(tokensCss).toContain("--conversation-list-panel-action-hover: var(--muted);");
  });
});
