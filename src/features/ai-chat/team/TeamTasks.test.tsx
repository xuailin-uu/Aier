import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";

import { TeamReceipt } from "./TeamTasks";
import type { TeamJob, TeamTurn } from "./team-api";

vi.mock("../../../components/ai-elements", () => ({
  MessageResponse: ({ children }: { children: ReactNode }) => <p>{children}</p>,
}));

function job(memberId: string, status: string): TeamJob {
  return {
    id: memberId, memberId, status, goal: "核查资料", report: "内部明细" + memberId,
    proof: "", acceptance: "核实来源", dependsOn: [], runIds: [], attempts: [], question: null,
  };
}

function receipt(values: Partial<TeamTurn>) {
  const turn: TeamTurn = {
    id: "turn", roomId: "room", text: "核对数据", mode: "dispatch", reason: "任务分工",
    status: "partial", summary: "仍需协调", createdAt: "2026-12-16T00:00:00Z", unread: true,
    mentions: [], materials: [], leaderId: "a", projectId: null, history: [],
    jobs: [job("a", "done"), job("b", "failed"), job("c", "blocked")],
    roster: ["a", "b", "c"].map(id => ({ id, name: "成员" + id, role: "分析", category: "", manual: false, modelId: "m", skillIds: null, mcpPluginIds: null })),
    ...values,
  };
  return renderToStaticMarkup(<TeamReceipt turn={turn} act={async () => {}} pending={false} onOpen={() => {}} />);
}

it("按已验收项计算进度。主控协调仅显示汇总，失败项可以单独重试", () => {
  const html = receipt({});
  expect(html).toContain("1 / 3");
  expect(html).toContain("成员b · 重试任务");
  expect(html).toContain("仍需协调");
  expect(html).toContain("确认接收");
  expect(html).not.toContain("内部明细");
  expect(html).not.toContain("成员c · 重试任务");
});

it("指定成员只显示实际参与者。手动接单与确认回执分离", () => {
  const html = receipt({ mode: "selected", jobs: [job("b", "waiting")], status: "waiting", unread: false, summary: "" });
  expect(html).toContain("指定成员");
  expect(html).toContain("成员b · 接单");
  expect(html).toContain("停止");
  expect(html).not.toContain("确认接收");
  expect(html).not.toContain("成员a");
});

it("讨论保留逐人的发言和明确分母", () => {
  const html = receipt({ mode: "discuss", jobs: [job("a", "done"), job("b", "done")] });
  expect(html).toContain("发言进度");
  expect(html).toContain("内部明细a");
  expect(html).toContain("内部明细b");
  expect(html).toContain("2 / 2");
});

it("路由失败可重试，澄清时不派单", () => {
  expect(receipt({ status: "failed", jobs: [] })).toContain("重试分工");
  expect(receipt({ status: "clarify", jobs: [] })).not.toContain("重试分工");
});
