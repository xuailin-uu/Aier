/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");

describe("AI 命令消息样式", () => {
  it("让长提示词换行后回到消息左边界", () => {
    expect(appCss).toMatch(
      /\.ai-chat-command-message\s*\{[^}]*display:\s*block;[^}]*text-align:\s*left;/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-command-message \.ai-chat-command-token\s*\{[^}]*margin-right:\s*var\(--space-2\);[^}]*vertical-align:\s*middle;/s,
    );
  });

  it("输入面板仅在第一行给命令标识预留空间", () => {
    expect(pageSource).toContain('data-command={commandLabel ?? undefined}');
    expect(pageSource).toContain('"--ai-chat-command-label-width"');
    expect(appCss).toMatch(
      /\.ai-chat-composer__input\[data-command\] textarea\s*\{[^}]*text-indent:\s*calc\(/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-composer__input\[data-command\] > \.ai-chat-command-token\s*\{[^}]*position:\s*absolute;/s,
    );
    expect(pageSource).toContain('toggleAttribute("data-scrolled"');
    expect(appCss).toMatch(
      /\.ai-chat-composer__input\[data-command\]\[data-scrolled\] > \.ai-chat-command-token\s*\{[^}]*visibility:\s*hidden;/s,
    );
  });
});
