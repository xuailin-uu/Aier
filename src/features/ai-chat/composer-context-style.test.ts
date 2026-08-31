/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const contextSource = readFileSync(
  new URL("../../components/ai-elements/context.tsx", import.meta.url),
  "utf8",
);

describe("输入面板工具按钮样式", () => {
  it("默认背景透明并保留悬停与展开反馈", () => {
    expect(appStyles).toMatch(
      /\.ai-chat-composer \.ai-element-context__trigger:not\(:hover\):not\(\[data-state="open"\]\) \{\s*background: transparent;\s*\}/,
    );
  });

  it("上下文按钮默认只显示图标并在移入面板显示百分比", () => {
    const triggerSource = contextSource.slice(
      contextSource.indexOf("export function ContextTrigger"),
      contextSource.indexOf("export type ContextContentProps"),
    );
    expect(triggerSource).toContain("{children ?? <ContextIcon />}");
    expect(triggerSource).not.toContain("<span>");
    expect(contextSource).toContain("<span>{displayPercent}</span>");
    expect(appStyles).toMatch(
      /\.ai-chat-composer \.ai-element-context__trigger \{[^}]*width: var\(--control-height-sm\);[^}]*padding: 0;/s,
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
      /\.ai-chat-composer \{[^}]*box-shadow: var\(--chat-composer-shadow\);[^}]*\}/s,
    );
  });
});
