import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";

import {
  aiModelQueryKey,
  aiProviderQueryKey,
  invalidateAiModelsAndProviders,
  invalidateAiProviders,
} from "./queries";

describe("AI 设置查询协作", () => {
  it("供应商保存只精确失效供应商查询", async () => {
    const client = new QueryClient();
    client.setQueryData(aiProviderQueryKey, []);
    client.setQueryData(aiModelQueryKey, []);

    await invalidateAiProviders(client);

    expect(client.getQueryState(aiProviderQueryKey)?.isInvalidated).toBe(true);
    expect(client.getQueryState(aiModelQueryKey)?.isInvalidated).toBe(false);
  });

  it("模型或级联删除同时失效模型与供应商统计", async () => {
    const client = new QueryClient();
    client.setQueryData(aiProviderQueryKey, []);
    client.setQueryData(aiModelQueryKey, []);

    await invalidateAiModelsAndProviders(client);

    expect(client.getQueryState(aiProviderQueryKey)?.isInvalidated).toBe(true);
    expect(client.getQueryState(aiModelQueryKey)?.isInvalidated).toBe(true);
  });
});
