/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const contextSource = readFileSync(
  new URL("../../components/ai-elements/context.tsx", import.meta.url),
  "utf8",
);
const aiChatPageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const popupSource = readFileSync(new URL("./ContextUsagePopup.tsx", import.meta.url), "utf8");
const commandMenuSource = readFileSync(
  new URL("./ComposerCommandMenu.tsx", import.meta.url),
  "utf8",
);
const promptPickerSource = readFileSync(
  new URL("../prompts/PromptPicker.tsx", import.meta.url),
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

  it("上下文用量面板整体缩小并内置压缩按钮", () => {
    expect(appStyles).toMatch(/\.ai-element-context__content \{[^}]*width:17rem;/);
    expect(appStyles).toMatch(/\.ai-element-context__compress \{[^}]*border:1px solid var\(--border\);/);
    expect(appStyles).toMatch(
      /\.ai-element-context__compress:hover:not\(:disabled\) \{[^}]*background:var\(--chat-composer-control-hover\);/,
    );
    expect(popupSource).toContain("ai-element-context__compress");
    expect(aiChatPageSource).toContain("<ContextUsagePopup");
    expect(aiChatPageSource).toContain("forceContextCompression: true");
  });

  it("为输入面板应用轻量语义阴影", () => {
    expect(tokens).toContain("--chat-composer-shadow:");
    expect(appStyles).toMatch(
      /\.ai-chat-composer \{[^}]*box-shadow: var\(--chat-composer-shadow\);[^}]*\}/s,
    );
  });

  it("提示词面板匹配完整输入面板宽度", () => {
    expect(aiChatPageSource).toContain("matchComposerWidth={surfacePromptPickerOpen || surfaceMcpPickerOpen}");
    expect(commandMenuSource).toContain("ai-chat-command-menu--composer-width");
    expect(appStyles).toMatch(
      /\.ai-chat-command-menu--composer-width \{\s*width: calc\(var\(--radix-popover-trigger-width\) \+ var\(--space-4\) \+ 2px\);\s*margin-left: calc\(0px - var\(--space-2\) - 1px\);\s*\}/,
    );
  });

  it("提示词搜索与分类标签筛选保持在同一行", () => {
    expect(appStyles).toMatch(
      /\.prompt-picker__header \{[^}]*display: flex;[^}]*align-items: center;[^}]*\}/s,
    );
    expect(appStyles).toMatch(
      /\.prompt-picker__search \{[^}]*flex: 1 1 auto;[^}]*\}/s,
    );
    expect(appStyles).toMatch(
      /\.prompt-picker__filters \{[^}]*flex: 0 0 auto;[^}]*grid-template-columns: repeat\(2, 7\.5rem\);[^}]*\}/s,
    );
  });

  it("提示词列表项不显示标签并收紧为两行高度", () => {
    expect(promptPickerSource).toContain("const promptRowHeight = 60;");
    expect(promptPickerSource).not.toContain('className="prompt-picker__tags"');
    expect(appStyles).not.toContain(".prompt-picker__tags");
  });
});
