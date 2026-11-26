import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { AgentToolCall } from "../../lib/ipc/bindings";

vi.mock("../../components/ai-elements", () => ({
  MessageResponse: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  Shimmer: ({ children }: { children: ReactNode }) => <span data-shimmer="true">{children}</span>,
}));

import { AgentTodoProgress } from "./AgentTodoProgress";
import { AgentExecution } from "./AgentThinking";

const call: AgentToolCall = {
  id: "call", name: "current_datetime", arguments: "{}", status: "completed",
  output: "result", textOffsetUtf16: 4, startedAtMs: null, durationMs: 10,
};

describe("Agent 文本展示顺序", () => {
  it("待办调用不截断正文，也不作为工具行显示", () => {
    const planning = { ...call, name: "write_todos", status: "running" as const };
    const html = renderToStaticMarkup(<AgentExecution calls={[planning]} content="过程说明后续正文" status="streaming" />);
    expect(html).toContain("过程说明后续正文");
    expect(html).not.toContain("ai-chat-agent-tool__trigger");
    expect(html).not.toContain("本轮待办");
    const mixed = renderToStaticMarkup(<AgentExecution calls={[planning, call]} content="过程说明后续正文" status="completed" />);
    expect(mixed.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(1);
    expect(mixed).toContain("日期时间查询");
  });

  it("收起时仅显示一条当前待办，完成后保留进度，清空快照后隐藏入口", () => {
    const html = renderToStaticMarkup(<AgentTodoProgress running todos={[
      { content: "准备", status: "completed" }, { content: "核对", status: "in_progress" },
      { content: "编译", status: "in_progress" }, { content: "交付", status: "pending" },
    ]} />);
    expect(html).toContain("1/4");
    expect(html).toContain("编译");
    expect(html).not.toContain("核对");
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain("is-spinning");
    const done = renderToStaticMarkup(<AgentTodoProgress running={false} todos={[{ content: "交付", status: "completed" }]} />);
    expect(done).toContain("1/1");
    expect(done).not.toContain("is-spinning");
    expect(renderToStaticMarkup(<AgentTodoProgress running todos={[]} />)).toBe("");
  });
  it("重连序号来自任务事件，终态清除 Wi-Fi 提示", () => {
    const view = (status: "streaming" | "failed", attempt: number) =>
      renderToStaticMarkup(<AgentExecution calls={[]} content="" status={status} reconnectAttempt={attempt} />);
    for (const attempt of [1, 5]) {
      expect(view("streaming", attempt)).toContain(`正在重连（${attempt}/5）`);
      expect(view("streaming", attempt)).toContain("lucide-wifi");
      expect(view("streaming", attempt)).not.toContain("正在思考");
    }
    expect(view("failed", 5)).not.toContain("正在重连");
  });
  it("连续输出的文字保持原有顺序且不显示正在思考", () => {
    const html = renderToStaticMarkup(
      <AgentExecution calls={[call]} content="过程说明最新输出" status="streaming" />,
    );
    expect(html).toContain("过程说明");
    expect(html.indexOf("最新输出")).toBeGreaterThan(html.indexOf("日期时间查询"));
    expect(html).not.toContain("正在思考");
  });

  it("MCP 服务执行中显示闪光，结束后停止", () => {
    const active = { ...call, name: "mcp__search__lookup", status: "running" as const };
    const html = renderToStaticMarkup(<AgentExecution calls={[active]} content="" status="streaming" />);
    expect(html).toContain('data-shimmer="true">正在使用 search MCP');
    expect(html).not.toContain("正在思考");
    const completed = renderToStaticMarkup(<AgentExecution calls={[{ ...active, status: "completed" }]} content="结果" status="completed" />);
    expect(completed).not.toContain('data-shimmer="true"');
  });

  it("单次工具与重复调用分组在执行中显示闪光", () => {
    const active = { ...call, status: "running" as const };
    const single = renderToStaticMarkup(<AgentExecution calls={[active]} content="" status="streaming" />);
    expect(single).toContain('data-shimmer="true">日期时间查询');
    const grouped = renderToStaticMarkup(<AgentExecution calls={[call, { ...active, id: "next" }]} content="" status="streaming" />);
    expect(grouped).toContain('data-shimmer="true">日期时间查询 · 2 次调用');
  });

  it("完成后过程文字和最终回复都直接可见，无需展开执行链路", () => {
    const html = renderToStaticMarkup(
      <AgentExecution calls={[call]} content="过程说明最终回复" status="completed" />,
    );
    expect(html).toContain("过程说明");
    expect(html).toContain("最终回复");
    expect(html.indexOf("最终回复")).toBeGreaterThan(html.indexOf("过程说明"));
    expect(html).not.toContain("正在思考");
    expect(html).not.toContain("ai-chat-agent-thinking__summary");
  });
});
