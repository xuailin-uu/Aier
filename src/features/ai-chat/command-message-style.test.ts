/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("AI 命令消息样式", () => {
  it("让命令块与提示词在同一水平轴线上居中对齐", () => {
    expect(appCss).toMatch(
      /\.ai-chat-command-message\s*\{[^}]*display:\s*flex;[^}]*flex-direction:\s*row;[^}]*align-items:\s*center;/s,
    );
    expect(appCss).not.toMatch(
      /\.ai-chat-command-message\s*\{[^}]*align-items:\s*baseline;/s,
    );
  });
});
