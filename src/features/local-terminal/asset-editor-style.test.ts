/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const assetStyles = readFileSync(new URL("./terminal-assets.css", import.meta.url), "utf8");

function cssRule(selector: string) {
  const marker = `${selector} {`;
  const lineStart = assetStyles.indexOf(`\n${marker}`);
  const start = lineStart >= 0 ? lineStart + 1 : assetStyles.indexOf(marker);
  const end = assetStyles.indexOf("}", start);
  return start >= 0 && end >= 0 ? assetStyles.slice(start, end + 1) : "";
}

describe("资产编辑器备注输入框样式", () => {
  it("默认与聚焦状态沿用表单输入框的语义边框", () => {
    const textareaRule = cssRule(".terminal-asset-editor textarea");
    const focusRule = cssRule(".terminal-asset-editor textarea:focus");

    expect(textareaRule).toContain("border: 1px solid var(--input);");
    expect(textareaRule).toContain("border-radius: var(--radius-sm);");
    expect(textareaRule).toContain("background: var(--card);");
    expect(textareaRule).toContain("color: var(--foreground);");
    expect(focusRule).toContain("border-color: var(--ring);");
    expect(focusRule).toContain("outline: 0;");
  });
});
