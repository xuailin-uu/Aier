import { describe, expect, it } from "vitest";
import { localDate, nextLabel, ruleLabel } from "./schedule-rule";

describe("定时任务", () => {
  it("使用本机日期区分今天、明天和跨年日期", () => {
    const now = new Date(2026, 11, 31, 9);
    expect(localDate(now)).toBe("2026-12-31");
    expect(nextLabel(now.toISOString(), now)).toBe("今天 09:00");
    expect(nextLabel(new Date(2027, 0, 1, 0, 5).toISOString(), now)).toBe("明天 00:05");
    expect(nextLabel(new Date(2027, 0, 2, 9).toISOString(), now)).toBe("2027-01-02 09:00");
  });
  it("完整说明每种安排和单次日期", () => {
    expect(ruleLabel({ kind: "once", date: "2027-01-01", time: "09:15" })).toBe("2027-01-01 09:15（仅一次）");
    expect(ruleLabel({ kind: "hourly", minute: 0 })).toBe("每小时 00 分");
    expect(ruleLabel({ kind: "daily", time: "09:00" })).toBe("每天 09:00");
    expect(ruleLabel({ kind: "workdays", time: "08:00" })).toBe("工作日 08:00");
    expect(ruleLabel({ kind: "weekly", time: "08:00", weekdays: [1, 3, 7] })).toBe("每周一、三、日 08:00");
    expect(ruleLabel({ kind: "monthly", day: 31, time: "23:30" })).toBe("每月 31 日 23:30");
    expect(ruleLabel({ kind: "yearly", month: 2, day: 29, time: "08:00" })).toBe("每年 2 月 29 日 08:00");
  });
});
