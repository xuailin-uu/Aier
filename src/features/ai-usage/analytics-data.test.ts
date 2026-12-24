import { describe, expect, it } from "vitest";
import {
  formatTokenTotal,
  formatUsageRate,
  formatJsonIfPossible,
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

  it("pretty-prints valid JSON response bodies and keeps non-JSON intact", () => {
    expect(formatJsonIfPossible('{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(formatJsonIfPossible("plain text")).toBe("plain text");
    expect(formatJsonIfPossible(null)).toBe("");
  });

  it("keeps missing token counts distinct from zero", () => {
    expect(formatTokenTotal(0, 0)).toBe("0");
    expect(formatTokenTotal(900, 300)).toBe("1.2K");
    expect(formatTokenTotal(null, null)).toBe("—");
    expect(formatTokenTotal(123, null)).toBe("—");
  });
});
