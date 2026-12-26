import { describe, expect, it } from "vitest";
import {
  formatTokenTotal,
  formatUsageRate,
  usageResponseJson,
  formatLatencyMs,
  formatPercent,
  formatTokenCount,
  statusTone,
} from "./analytics-data";

describe("ai usage analytics formatting", () => {
  it("formats token counts, latency and percentages without fabricating missing values", () => {
    expect(formatTokenCount(null)).toBe("—");
    expect(formatTokenCount(850)).toBe("850");
    expect(formatTokenCount(12_400)).toBe("12.4K");
    expect(formatTokenCount(1_250_000)).toBe("1.25M");
    expect(formatLatencyMs(null)).toBe("—");
    expect(formatLatencyMs(653)).toBe("653ms");
    expect(formatLatencyMs(16_960)).toBe("16.96s");
    expect(formatPercent(null)).toBe("—");
    expect(formatPercent(91.6)).toBe("91.6%");
  });

  it("does not round small nonzero per-minute rates to zero", () => {
    expect(formatUsageRate(4 / 1440, "RPM")).toBe("<0.01 RPM");
    expect(formatUsageRate(0, "TPM")).toBe("0 TPM");
    expect(formatUsageRate(1.2345, "TPM")).toBe("1.23 TPM");
    expect(formatUsageRate(null, "RPM")).toBe("—");
  });

  it("maps HTTP status codes to semantic tones", () => {
    expect(statusTone(200)).toBe("success");
    expect(statusTone(429)).toBe("warning");
    expect(statusTone(502)).toBe("error");
    expect(statusTone(null)).toBe("muted");
  });

  it("keeps a structured response separate from message-derived execution state", () => {
    const item = { isLegacy: true, outcome: "failed", statusCode: null, errorCode: "ai.cancelled",
      inputTokens: 0, outputTokens: null };
    const detail = { item, failureMessage: "已取消", responseBody: null };
    expect(JSON.parse(usageResponseJson(detail))).toEqual({
      source: "message", status: "failed", http_status: null,
      error: { code: "ai.cancelled", message: "已取消" },
      usage: { input_tokens: 0, output_tokens: null },
    });
    const http = { ...detail, item: { ...item, isLegacy: false, statusCode: 429 } };
    expect(usageResponseJson({ ...http, responseBody: '{"status":"failed"}' })).toBe('{\n  "status": "failed"\n}');
    expect(JSON.parse(usageResponseJson({ ...http, responseBody: '{"error":' }))).toMatchObject({
      source: "call_log", status: "failed", http_status: 429, body: '{"error":',
    });
  });

  it("keeps missing token counts distinct from zero", () => {
    expect(formatTokenTotal(0, 0)).toBe("0");
    expect(formatTokenTotal(900, 300)).toBe("1.2K");
    expect(formatTokenTotal(null, null)).toBe("—");
    expect(formatTokenTotal(123, null)).toBe("—");
  });
});
