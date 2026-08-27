/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { formatMessageDateTime } from "./message-time";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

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
