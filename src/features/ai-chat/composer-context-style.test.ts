/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("输入面板工具按钮样式", () => {
  it("默认背景透明并保留悬停与展开反馈", () => {
    expect(appStyles).toMatch(
      /\.ai-chat-composer \.ai-element-context__trigger:not\(:hover\):not\(\[data-state="open"\]\) \{\s*background: transparent;\s*\}/,
    );
  });

  it("统一上传附件、模型、参数与上下文按钮的悬停背景", () => {
    expect(tokens).toContain("--chat-composer-control-hover: #e9ebf1;");
    expect(appStyles).toContain(
      ".ai-chat-composer__tools > .icon-button:hover:not(:disabled)",
    );
    expect(appStyles).toContain(".ai-chat-model > button:hover:not(:disabled)");
    expect(appStyles).toContain(".ai-chat-extra-body-control:hover");
    expect(appStyles).toContain(".ai-chat-composer .ai-element-context__trigger:hover");
    expect(appStyles).toMatch(
      /\.ai-chat-composer__tools > \.icon-button:hover:not\(:disabled\),[\s\S]*?background: var\(--chat-composer-control-hover\);/,
    );
  });

  it("为输入面板应用轻量语义阴影", () => {
    expect(tokens).toContain("--chat-composer-shadow:");
    expect(appStyles).toMatch(
      /\.ai-chat-composer \{\s*box-shadow: var\(--chat-composer-shadow\);\s*\}/,
    );
  });
});
