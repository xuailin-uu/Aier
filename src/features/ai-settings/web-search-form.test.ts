import { describe, expect, it } from "vitest";

import type { WebSearchProviderConfig } from "../../lib/ipc/bindings";
import {
  apiKeyChangeForDraft,
  eligibleDefaultProviders,
  parseBoundedInteger,
} from "./web-search-form";

const eligibleProvider: WebSearchProviderConfig = {
  provider: "tavily",
  hasApiKey: true,
  enabled: true,
  testStatus: "success",
  lastTestedAt: "2026-09-01T00:00:00Z",
  updatedAt: "2026-09-01T00:00:00Z",
};

describe("联网搜索设置表单", () => {
  it("默认引擎只保留已配置、测试成功并启用的供应商", () => {
    const providers: WebSearchProviderConfig[] = [
      eligibleProvider,
      { ...eligibleProvider, provider: "serpApi", enabled: false },
      { ...eligibleProvider, provider: "exa", testStatus: "failed" },
      { ...eligibleProvider, provider: "duckDuckGo", hasApiKey: false },
      { ...eligibleProvider, provider: "duckDuckGo", hasApiKey: false, testStatus: "untested" },
    ];

    expect(eligibleDefaultProviders(providers).map(({ provider }) => provider)).toEqual([
      "tavily",
      "duckDuckGo",
    ]);
  });

  it("空密钥草稿不会覆盖已保存密钥", () => {
    expect(apiKeyChangeForDraft("   ")).toEqual({ type: "unchanged" });
    expect(apiKeyChangeForDraft("  secret  ")).toEqual({
      type: "replace",
      value: "secret",
    });
  });

  it("只接受范围内整数", () => {
    expect(parseBoundedInteger("5", 1, 10)).toBe(5);
    expect(parseBoundedInteger("0", 1, 10)).toBeNull();
    expect(parseBoundedInteger("3.5", 1, 10)).toBeNull();
    expect(parseBoundedInteger("60001", 1_000, 60_000)).toBeNull();
  });
});
