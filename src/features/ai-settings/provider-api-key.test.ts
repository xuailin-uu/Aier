import { describe, expect, it } from "vitest";

import { formatProviderApiKeyPreview } from "./provider-api-key";

describe("供应商 API Key 预览", () => {
  it("只展示前六位和后四位真实字符", () => {
    expect(formatProviderApiKeyPreview("sk-proj-1234567890abcdef")).toBe("sk-pro••••••cdef");
  });

  it("短密钥全部遮盖，按 Unicode 字符截取", () => {
    expect(formatProviderApiKeyPreview("1234567890")).toBe("••••••");
    expect(formatProviderApiKeyPreview("🔑12345隐藏6789")).toBe("🔑12345••••••6789");
  });
});
