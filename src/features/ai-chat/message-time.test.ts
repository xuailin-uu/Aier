/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import {
  formatElapsedDuration,
  formatMessageDateTime,
  formatProcessedDuration,
} from "./message-time";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("formatProcessedDuration", () => {
  it("按完整秒显示处理耗时并在一分钟处进位", () => {
    expect(formatElapsedDuration(10_000, 10_999)).toBe("0分钟0秒");
    expect(formatElapsedDuration(10_000, 11_000)).toBe("0分钟1秒");
    expect(formatElapsedDuration(10_000, 69_999)).toBe("0分钟59秒");
    expect(formatElapsedDuration(10_000, 70_000)).toBe("1分钟0秒");
    expect(formatProcessedDuration("1分钟0秒")).toBe("已处理 1分钟0秒");
  });

  it("按真实时间差计算长任务耗时，不依赖刷新次数", () => {
    expect(formatElapsedDuration(10_000, 3_671_000)).toBe("61分钟1秒");
  });

  it("系统时钟回拨或无效时间不会显示负数和 NaN", () => {
    expect(formatElapsedDuration(10_000, 9_000)).toBe("0分钟0秒");
    expect(formatElapsedDuration(Number.NaN, 10_000)).toBe("0分钟0秒");
    expect(formatElapsedDuration(10_000, Number.POSITIVE_INFINITY)).toBe("0分钟0秒");
  });

  it("将浅灰分割线放在耗时文字和完成摘要下方", () => {
    expect(appStyles).toMatch(
      /\.ai-chat-agent-thinking__duration,.ai-chat-agent-thinking__summary \{[^}]*border-bottom:1px solid var\(--border-subtle\);/,
    );
    expect(appStyles).not.toMatch(
      /\.ai-chat-agent-thinking \{[^}]*border-bottom:/,
    );
  });
});

function localIso(year: number, month: number, day: number, hour: number, minute: number): string {
  return new Date(year, month - 1, day, hour, minute).toISOString();
}

describe("formatMessageDateTime", () => {
  const now = new Date(2024, 0, 8, 12, 0);

  it("只显示今天消息的时间", () => {
    expect(formatMessageDateTime(localIso(2024, 1, 8, 9, 5), now)).toBe("09:05");
  });

  it("为最近七天的消息显示星期和时间", () => {
    expect(formatMessageDateTime(localIso(2024, 1, 7, 23, 43), now)).toBe(
      "星期日 23:43",
    );
    expect(formatMessageDateTime(localIso(2024, 1, 1, 23, 43), now)).toBe(
      "星期一 23:43",
    );
  });

  it("为超过七天的消息显示月日和时间", () => {
    expect(formatMessageDateTime(localIso(2023, 12, 31, 23, 43), now)).toBe(
      "12月31日 23:43",
    );
    expect(
      formatMessageDateTime(
        localIso(2024, 7, 22, 23, 43),
        new Date(2024, 6, 30, 12, 0),
      ),
    ).toBe("7月22日 23:43");
  });

  it("忽略无效时间", () => {
    expect(formatMessageDateTime("invalid", now)).toBe("");
  });

  it("将消息时间字号从 10px 提升到 12px 语义令牌", () => {
    expect(appStyles).toMatch(
      /\.ai-chat-message__meta time \{[^}]*font-size:\s*var\(--text-xs\);/,
    );
  });
});
