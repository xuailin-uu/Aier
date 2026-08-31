import { describe, expect, it } from "vitest";

import { formatProviderApiKeyPreview } from "./provider-api-key";

describe("供应商 API Key 预览", () => {
  it("只展示前六位和后四位真实字符", () => {
    expect(formatProviderApiKeyPreview("sk-proj-1234567890abcdef")).toBe("sk-pro••••••cdef");
  });

  it("不足十一位时不重复首尾字符", () => {
    expect(formatProviderApiKeyPreview("1234567890")).toBe("1234567890");
  });
});
