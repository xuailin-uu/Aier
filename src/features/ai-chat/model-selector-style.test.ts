/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("模型选择器供应商标题", () => {
  it("只显示供应商名称，不显示供应商图标", () => {
    expect(pageSource).toContain("<ModelSelectorGroup heading={provider} key={provider}>");
    expect(pageSource).not.toContain(
      'heading={<AiIconName icon={candidates[0]?.providerIcon} kind="provider">',
    );
  });

  it("使用减小 3px 的灰色分组标题", () => {
    expect(tokens).toContain("--text-model-provider: 0.6875rem;");
    expect(appStyles).toMatch(
      /\.ai-element-model-selector__group \[cmdk-group-heading\] \{\s*color: var\(--menu-muted-foreground\);\s*font-size: var\(--text-model-provider\);\s*\}/,
    );
  });
});
