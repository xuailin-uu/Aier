import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { AgentToolCall, AiSubagentRun } from "../../lib/ipc/bindings";
import { AgentExecution, SubagentExecution } from "./AgentThinking";
import { buildAgentExecutionLayout, delegationAssignment, subagentToolRows } from "./agent-execution-model";
import { acceptsMail, branchQueryKey, indexSubagentRuns } from "./subagent-runs";

const call: AgentToolCall = {
  name: "spawn_agent", id: "subagent:a", status: "completed", textOffsetUtf16: 0,
  arguments: JSON.stringify({
    role: "researcher", name: "核对 <进程> $user/来源", description: "核实已退出的 PID",
    prompt: "Skills: private\nFULL_ASSIGNMENT", context: { mode: "fork" },
  }),
  output: "accepted", durationMs: 1, startedAtMs: 0,
};
const first: AiSubagentRun = {
  id: "branch", runId: "run1", ordinal: 1, state: "succeeded", description: "第一轮",
  name: "核对来源", result: "OLD_REPORT", parentCallId: call.id,
};
const other: AiSubagentRun = { ...first, id: "branch2", runId: "runB", parentCallId: "subagent:b", result: "OTHER" };
const follow: AiSubagentRun = { ...first, runId: "run2", ordinal: 2, parentCallId: "subagent:a2",
  state: "failed", description: "补充证据", result: "检查失败 $user/补充" };

it("separates the task title and short objective from detailed instructions", () => {
  const assignment = delegationAssignment(call);
  expect(assignment).toEqual({ title: "核对 <进程> 来源", objective: "核实已退出的 PID", mode: "fork" });
  const task = { ...call, name: "task", arguments: JSON.stringify({
    subagent_type: "researcher", description: "Skills: some\nFULL_ASSIGNMENT", name: "检查", summary: "证据",
  }) };
  expect(delegationAssignment(task)).toEqual({ title: "检查", objective: "证据" });
  expect(delegationAssignment({ ...task, arguments: '{"subagent_type":"verifier","description":"Skills: a\\n历史任务"}' }))
    .toEqual({ title: "复核子智能体", objective: "历史任务" });
  expect(delegationAssignment({ ...call, arguments: "{}" })).toBeNull();
  expect(delegationAssignment({ ...call, name: "followup_task" })).toBeNull();
});

it("keys active and earlier rounds by identity, regardless of order or equal names", () => {
  const runs = indexSubagentRuns([follow, other, first]);
  expect(runs.get("subagent:a")).toEqual([first, follow]);
  expect(runs.get("subagent:a2")).toBe(runs.get("subagent:a"));
  expect(runs.get("subagent:b")).toEqual([other]);
  expect([first, follow, { ...first, state: "running" as const }].map(row => acceptsMail(row.state))).toEqual([false, false, true]);
});

it("only associates receipts for the selected conversation and round", () => {
  const receipt = { ...call, id: "read", name: "read_file", parentCallId: call.id };
  const unrelated = { ...receipt, parentCallId: "subagent:b" };
  const stages = buildAgentExecutionLayout([call, receipt], "", "completed").stages;
  expect(stages).toHaveLength(1);
  expect(stages[0]?.kind === "tool" && stages[0].delegation?.tools[0]?.call.id).toBe("read");
  const messages = [{ conversationId: "a", toolCalls: [receipt, unrelated] }, { conversationId: "b", toolCalls: [receipt] }];
  expect(subagentToolRows(messages, "a", call.id).map(row => row.call.id)).toEqual(["read"]);
  expect(subagentToolRows(messages, "a", null)).toEqual([]);
  expect(subagentToolRows([], "a", call.id, [receipt, unrelated]).map(row => row.call.id)).toEqual(["read"]);
  expect(subagentToolRows(messages, "a", call.id, [receipt])).toHaveLength(1);
});

it.each([
  ["failed", "失败"],
  ["running", "执行中"],
  ["paused", "待确认继续"],
] as const)("shows the latest %s round with read-only navigation", (state, label) => {
  const client = new QueryClient();
  const latest = { ...follow, state, result: state === "failed" ? follow.result : null };
  client.setQueryData(branchQueryKey("a"), [latest, other, first]);
  const html = renderToStaticMarkup(<QueryClientProvider client={client}>
    <SubagentExecution calls={[call]} callId={call.id} conversationId="a" status="completed" messages={[]} />
  </QueryClientProvider>);
  expect(html).toContain("核对 &lt;进程&gt; 来源");
  expect(html).toContain("继承上下文");
  expect(html).toContain("第 2 轮 / 共 2 轮");
  expect(html).toContain(label);
  if (state === "failed") expect(html).toContain("检查失败 补充");
  expect(html).toContain('aria-label="上一轮"');
  expect(html).toContain('aria-label="下一轮"');
  expect(html).toContain('aria-label="刷新执行记录"');
  expect(html).not.toMatch(/补充消息|追加任务|中断本轮/);
  expect(html).not.toMatch(/OLD_REPORT|OTHER|\$user\/|FULL_ASSIGNMENT/);
  client.clear();
});

it("keeps branch creation distinct from a completed child result", () => {
  const html = renderToStaticMarkup(<AgentExecution calls={[call]} content="" status="streaming" />);
  expect(html).toContain("已创建");
  expect(html).toContain("核对 &lt;进程&gt; 来源 · 核实已退出的 PID");
  expect(html).not.toContain("调研子智能体");
});
