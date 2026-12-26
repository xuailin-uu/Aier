import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { sparkSamples, TokenTrendChart } from "./usage-charts";

const point = {
  bucket: "2026-12-25", inputTokens: 10, outputTokens: 2, requests: 1,
  cacheCreationTokens: null, cacheReadTokens: null, cacheHitRate: null,
  avgFirstTokenMs: null, avgTotalDurationMs: null,
};

describe("Token 使用趋势", () => {
  it("缺少缓存数据时仍展示全部标签并禁用缺失项", () => {
    const markup = renderToStaticMarkup(<TokenTrendChart data={[point]} />);
    for (const label of ["Cache Creation", "Cache Read", "Cache Hit Rate"]) {
      expect(markup).toMatch(new RegExp(`<button[^>]*disabled[^>]*><span[^>]*></span>${label}</button>`));
    }
  });

  it("保留可切换的零值曲线，区分未采集的命中率", () => {
    const markup = renderToStaticMarkup(
      <TokenTrendChart data={[{ ...point, cacheCreationTokens: 0, cacheReadTokens: 0 }]} />,
    );
    expect(markup).toMatch(/aria-pressed="true"[^>]*><span[^>]*><\/span>Cache Creation/);
    expect(markup).toMatch(/aria-pressed="true"[^>]*><span[^>]*><\/span>Cache Read/);
    expect(markup).toMatch(/disabled[^>]*><span[^>]*><\/span>Cache Hit Rate/);
  });
});

describe("指标卡趋势", () => {
  const activity = {
    bucket: "2026-12-25", agentRuns: 3, successRate: null, modelCalls: 8, toolCalls: 4, rpm: 0, modelsAdded: 2,
  };
  const data = {
    generatedAt: "2026-12-26T00:00:00Z", range: { custom: { start: "2026-12-24", end: "2026-12-26" } },
    trend: [point], activity: [activity],
  };

  it("时间轴包含选择的首尾日期，按对应指标绘图，空白日期计数归零", () => {
    for (const [key, value] of [["agentRuns", 3], ["modelCalls", 8], ["toolCalls", 4], ["tokens", 12], ["modelsAdded", 2]] as const) {
      expect(sparkSamples(data, key).map(([, y]) => y)).toEqual([0, value, 0]);
    }
  });

  it("未采集的速率、耗时和成功率留空，保留真实零值", () => {
    expect(sparkSamples(data, "rpm").map(([, y]) => y)).toEqual([null, 0, null]);
    expect(sparkSamples(data, "successRate").every(([, y]) => y === null)).toBe(true);
    expect(sparkSamples(data, "avgFirstTokenMs").every(([, y]) => y === null)).toBe(true);
    expect(sparkSamples({ ...data, activity: [] }, "agentRuns")).toEqual([]);
  });

  it("单天按小时展示，多年空档只绘制边界", () => {
    const hourly = sparkSamples({ ...data, range: { custom: { start: point.bucket, end: point.bucket } },
      activity: [{ ...activity, bucket: point.bucket + " 13:00" }] }, "agentRuns");
    expect(hourly.map(([t]) => new Date(t).getUTCHours())).toEqual([0, 1, 12, 13, 14, 22, 23]);
    const long = sparkSamples({ ...data, range: { custom: { start: "1990-01-01", end: point.bucket } } }, "agentRuns");
    expect(long.map(([, y]) => y)).toEqual([0, 0, 0, 3]);
  });
});
