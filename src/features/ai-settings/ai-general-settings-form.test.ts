import { describe, expect, it } from "vitest";

import {
  DEFAULT_CONTEXT_COMPRESSION_MAX_TOKENS,
  parseContextCompressionMaxTokens,
} from "./ai-general-settings-form";

describe("AI 通用设置", () => {
  it("默认将压缩摘要限制为 8000 tokens", () => {
    expect(DEFAULT_CONTEXT_COMPRESSION_MAX_TOKENS).toBe(8_000);
  });

  it("只接受 256 到 32768 之间的整数", () => {
    expect(parseContextCompressionMaxTokens("256")).toBe(256);
    expect(parseContextCompressionMaxTokens("8000")).toBe(8_000);
    expect(parseContextCompressionMaxTokens("32768")).toBe(32_768);
    expect(parseContextCompressionMaxTokens("255")).toBeNull();
    expect(parseContextCompressionMaxTokens("32769")).toBeNull();
    expect(parseContextCompressionMaxTokens("8000.5")).toBeNull();
  });
});
