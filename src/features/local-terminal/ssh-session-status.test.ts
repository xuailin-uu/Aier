/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const statusSource = readFileSync(
  new URL("./SshSessionStatus.tsx", import.meta.url),
  "utf8",
);

describe("SSH 会话状态刷新生命周期", () => {
  it("每三秒刷新并在标签切换时复用上一份有效状态", () => {
    expect(statusSource).toContain("const ACTIVE_REFRESH_INTERVAL_MS = 3_000;");
    expect(statusSource).toContain("gcTime: Infinity");
    expect(statusSource).toContain("refetchInterval: target ? ACTIVE_REFRESH_INTERVAL_MS : false");
    expect(statusSource).toContain("refetchOnMount: false");
    expect(statusSource).toContain(
      "queryClient.getQueryData<SshSessionMetrics>(queryKey) ?? metrics",
    );
  });
});
