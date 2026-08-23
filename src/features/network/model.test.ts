import { describe, expect, it } from "vitest";

import {
  adapterAddresses,
  appendTrafficPoint,
  formatBitsPerSecond,
  formatBytes,
  riskScoreLabel,
  trafficPath,
  trafficPointsForRange,
  trafficTimeLabel,
  trafficVolumeForRange,
} from "./model";

describe("network model", () => {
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
