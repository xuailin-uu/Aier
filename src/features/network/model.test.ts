import { describe, expect, it } from "vitest";

import {
  adapterAddresses,
  appendSpeedResult,
  speedQuality,
  speedResultLabel,
  appendTrafficPoint,
  formatBitsPerSecond,
  formatLinkSpeed,
  speedSampleDescription,
  formatBytes,
  riskScoreLabel,
  trafficPath,
  trafficPointsForRange,
  trafficTimeLabel,
  trafficVolumeForRange,
} from "./model";

describe("network model", () => {
  it("keeps a valid byte unit on fractional chart ticks", () => {
    expect(formatBytes(0.75)).toBe("1 B");
  });

  it("keeps a bounded traffic history and ignores duplicate samples", () => {
    let points = appendTrafficPoint([], { sampledAt: "one", upload: 1, download: 2 }, 2);
    points = appendTrafficPoint(points, { sampledAt: "one", upload: 3, download: 4 }, 2);
    points = appendTrafficPoint(points, { sampledAt: "two", upload: 5, download: 6 }, 2);
    points = appendTrafficPoint(points, { sampledAt: "three", upload: 7, download: 8 }, 2);

    expect(points).toEqual([
      { sampledAt: "two", upload: 5, download: 6 },
      { sampledAt: "three", upload: 7, download: 8 },
    ]);
  });

  it("creates a finite chart path for zero traffic", () => {
    expect(
      trafficPath(
        [
          { sampledAt: "one", upload: 0, download: 0 },
          { sampledAt: "two", upload: 0, download: 0 },
        ],
        "download",
        100,
        40,
      ),
    ).toBe("M0.00 40.00 C18.00 40.00 82.00 40.00 100.00 40.00");
  });

  it("selects a bounded history and totals the selected interval", () => {
    const points = [
      { sampledAt: "one", upload: 4, download: 8 },
      { sampledAt: "two", upload: 8, download: 12 },
      { sampledAt: "three", upload: 2, download: 6 },
    ];

    const selected = trafficPointsForRange(points, 2);
    expect(selected).toEqual(points.slice(1));
    expect(trafficVolumeForRange(selected)).toEqual({ upload: 10, download: 18 });
  });

  it("formats byte and link-speed units", () => {
    expect(formatBytes(1_048_576)).toBe("1.00 MiB");
    expect(formatBitsPerSecond(1_000_000_000)).toBe("1.00 Gbps");
    expect(formatLinkSpeed(1_000_000_000, 1_000_000_000)).toBe("1000/1000 (Mbps)");
    expect(formatLinkSpeed(2_500_000_000, 100_000_000)).toBe("2500/100 (Mbps)");
    expect(formatLinkSpeed(null, 0)).toBe("未知/未知 (Mbps)");
    expect(formatLinkSpeed(1_234_567, Number.NaN)).toBe("1.23/未知 (Mbps)");
  });

  it("formats sampled timestamps and rejects invalid input", () => {
    const sampledAt = new Date(2026, 0, 2, 8, 5, 9).toISOString();
    expect(trafficTimeLabel(sampledAt)).toBe("08:05:09");
    expect(trafficTimeLabel("not-a-date")).toBe("—");
  });

  it("splits useful adapter addresses by IP family", () => {
    const addresses = adapterAddresses({
      id: "adapter:wi-fi",
      name: "Wi-Fi",
      description: "Wireless adapter",
      kind: "wifi",
      status: "up",
      isPrimary: true,
      addresses: ["127.0.0.1/8", "192.168.1.12/24", "::1/128", "fe80::1/64"],
      gateways: ["192.168.1.1"],
      macAddress: "00:00:00:00:00:00",
      mtu: 1500,
      receiveLinkSpeedBps: 1_000_000_000,
      transmitLinkSpeedBps: 1_000_000_000,
      dhcpEnabled: true,
      uploadBytesPerSecond: 0,
      downloadBytesPerSecond: 0,
      uploadedBytes: 0,
      downloadedBytes: 0,
    });

    expect(addresses).toEqual({
      ipv4: ["192.168.1.12/24"],
      ipv6: ["fe80::1/64"],
    });
  });

  it("labels IP risk scores without presenting them as a guarantee", () => {
    expect(riskScoreLabel(12)).toBe("低风险");
    expect(riskScoreLabel(65)).toBe("较高风险");
    expect(riskScoreLabel(null)).toBe("暂无数据");
  });
});

function speedResult(latencyMs: number | null, success = true, timedOut = false) {
  return { siteId: "site", testedAt: "2026-11-06T00:00:00Z", success, latencyMs, timedOut, message: null };
}

describe("lightweight HTTP latency", () => {
  it("keeps quality, latency, HTTP status and failures in compact tooltips", () => {
    expect(speedSampleDescription({ ...speedResult(28), message: "HTTP 206 · 请求至响应头（含 DNS、连接与 TLS）" })).toBe("优 · 28ms · HTTP 206");
    expect(speedSampleDescription({ ...speedResult(null, false), message: "连接失败" })).toBe("失败 · 连接失败");
    expect(speedSampleDescription(speedResult(null, false, true))).toBe("超时");
  });
  it.each([
    [0, "excellent"], [100, "excellent"], [101, "good"],
    [300, "good"], [301, "slow"], [3999, "slow"],
  ] as const)("classifies the %ims boundary as %s", (latency, quality) => {
    expect(speedQuality(speedResult(latency))).toBe(quality);
  });

  it("distinguishes timeout and connection failure from a measured response", () => {
    expect(speedResultLabel(undefined)).toBe("待测试");
    expect(speedResultLabel(speedResult(0))).toBe("0ms");
    expect(speedResultLabel(speedResult(null, false, true))).toBe("超时");
    expect(speedResultLabel(speedResult(null, false))).toBe("失败");
    expect(speedQuality(speedResult(null, false))).toBe("unavailable");
  });

  it("retains only the latest eight real samples, including failures", () => {
    const history = Array.from({ length: 10 }, (_, index) => speedResult(index));
    const result = speedResult(null, false, true);
    expect(appendSpeedResult(history, result)).toEqual([...history.slice(-7), result]);
    expect(appendSpeedResult([], result)).toEqual([result]);
  });
});
