import { describe, expect, it } from "vitest";

import type { TranslationProviderConfig } from "../../lib/ipc/bindings";
import {
  eligibleTranslationProviders,
  translationTestStatusLabel,
} from "./translation-form";

function provider(
  overrides: Partial<TranslationProviderConfig> = {},
): TranslationProviderConfig {
  return {
    provider: "tencent",
    enabled: true,
    configured: true,
    configurationStatus: "ready",
    credentialFields: [],
    capabilities: {
      supportsAutoDetect: true,
      sourceLanguages: [],
      targetLanguages: [],
      maxTextLength: 2_000,
    },
    testStatus: "success",
    lastTestedAt: null,
    lastTestLatencyMs: null,
    lastTestError: null,
    updatedAt: "2026-09-01T00:00:00Z",
    ...overrides,
  };
}

describe("translation settings helpers", () => {
  it("only exposes configured, enabled and successfully tested providers", () => {
    const providers = [
      provider(),
      provider({ provider: "baidu", enabled: false }),
      provider({ provider: "youdao", configured: false }),
      provider({ provider: "aliyun", testStatus: "quotaExceeded" }),
    ];
    expect(eligibleTranslationProviders(providers).map((item) => item.provider)).toEqual([
      "tencent",
    ]);
  });

  it("uses the requested failure categories in labels", () => {
    expect(translationTestStatusLabel("authenticationFailed")).toBe("鉴权失败");
    expect(translationTestStatusLabel("quotaExceeded")).toBe("余额或配额不足");
    expect(translationTestStatusLabel("timeout")).toBe("接口超时");
    expect(translationTestStatusLabel("unsupportedLanguage")).toBe("不支持语言");
    expect(translationTestStatusLabel("unavailable")).toBe("服务不可用");
  });
});
