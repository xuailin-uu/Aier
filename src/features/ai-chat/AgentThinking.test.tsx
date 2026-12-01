import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { AgentToolCall } from "../../lib/ipc/bindings";

vi.mock("../../components/ai-elements", () => ({
  MessageResponse: ({ children, isAnimating }: { children: ReactNode; isAnimating: boolean }) =>
    <div data-streaming={isAnimating}>{children}</div>,
  Shimmer: ({ children }: { children: ReactNode }) => <span data-shimmer="true">{children}</span>,
}));

import { AgentTodoProgress } from "./AgentTodoProgress";
import { AgentExecution, AgentFileChanges } from "./AgentThinking";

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
    expect(mixed).toContain("查询日期时间");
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
    expect(done).toContain('data-icon="approved"');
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
    expect(html.indexOf("最新输出")).toBeGreaterThan(html.indexOf("查询日期时间"));
    expect(html).not.toContain("正在思考");
  });

  it("MCP 行同时显示服务和工具名称，结束后停止闪光", () => {
    const active = { ...call, name: "mcp__search__lookup", status: "running" as const };
    const html = renderToStaticMarkup(<AgentExecution calls={[active]} content="" status="streaming" />);
    expect(html).toContain('data-shimmer="true">正在调用 search MCP · lookup');
    expect(html).not.toContain("正在思考");
    const completed = renderToStaticMarkup(<AgentExecution calls={[{ ...active, status: "completed" }]} content="结果" status="completed" />);
    expect(completed).not.toContain('data-shimmer="true"');
  });

  it("运行中和历史回放均按时间交错显示说明、重复工具、命令与末段回复", () => {
    const firstText = "先查🔎配置";
    const nextText = "找到配置，接着验证";
    const content = firstText + nextText + "验证结束";
    const calls = [
      { ...call, name: "mcp__search__lookup", textOffsetUtf16: firstText.length },
      { ...call, id: "cmd", name: "execute", textOffsetUtf16: firstText.length, arguments: '{"runtime":"windows-pwsh","command":"private-command"}' },
      { ...call, id: "again", name: "mcp__search__lookup", textOffsetUtf16: firstText.length + nextText.length },
    ];
    for (const status of ["streaming", "completed"] as const) {
      const html = renderToStaticMarkup(<AgentExecution calls={calls} content={content} status={status} />);
      expect(html).toMatch(/先查🔎配置.*?search MCP · lookup.*?运行 PowerShell 7 命令.*?找到配置，接着验证.*?search MCP · lookup.*?验证结束/s);
      expect(html.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(3);
      expect(html).toContain('data-streaming="false">先查🔎配置');
      expect(html).toContain(`data-streaming="${status === "streaming"}">验证结束`);
      expect(html).not.toContain("private-command");
      expect(html).not.toContain("开始调用 search");
    }
  });

  it("折叠标题只显示动作和文件名，失败记录不带计数", () => {
    const calls: AgentToolCall[] = [
      call, { ...call, id: "time2", status: "failed" },
      { ...call, id: "edit1", name: "edit_file", arguments: '{"path":"1.py"}' },
      { ...call, id: "edit2", name: "edit_file", arguments: '{"path":"2.html"}' },
      { ...call, id: "time3" },
    ];
    const html = renderToStaticMarkup(<AgentExecution calls={calls} content="" status="completed" />);
    expect(html.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(3);
    expect(html).toContain(">查询日期时间 · 有失败记录<");
    expect(html).toContain(">编辑 1.py、2.html<");
    expect(html).toContain(">查询日期时间<");
    expect(html).not.toMatch(/[×x]\s*\d|\d+\s*项/);
  });

  it("模型尚未给出文字时，先显示接收反馈，再按真实调用提供进度", () => {
    const render = (calls: AgentToolCall[]) => renderToStaticMarkup(
      <AgentExecution calls={calls} content="" status="streaming" />);
    expect(render([])).toContain("已收到消息");
    const reading = { ...call, name: "read_file", arguments: '{"file_path":"/project/README.md"}', status: "running" as const };
    const html = render([reading]);
    expect(html).not.toContain("开始");
    expect(html).toContain('data-shimmer="true">正在读取 README.md');
    expect(html).not.toContain("已收到消息");
  });

  it("询问、思考与后续命令依次替换当前状态", () => {
    const render = (calls: AgentToolCall[]) => renderToStaticMarkup(
      <AgentExecution calls={calls} content="" status="streaming" />);
    const ask = { ...call, name: "ask_user_question", status: "running" as const };
    expect(render([ask])).toContain("正在询问用户问题");
    expect(render([ask])).not.toMatch(/开始调用|正在思考/);
    const done = { ...ask, status: "completed" as const };
    const idle = render([done]);
    expect(idle).toContain("正在思考");
    expect(idle.slice(idle.indexOf('data-status="thinking"'))).not.toContain("chevron");
    const cmd = { ...ask, id: "cmd", name: "execute" };
    const active = render([done, cmd]);
    expect(active).toContain("执行沙箱命令");
    expect(active).not.toContain("正在思考");
    expect(render([done, {...cmd, status: "completed"}])).toContain("正在思考");
  });

  it("图片与搜索显示自己的活动，搜索完成后恢复等待状态", () => {
    const render = (props: Partial<React.ComponentProps<typeof AgentExecution>>) => renderToStaticMarkup(
      <AgentExecution calls={[]} content="" status="streaming" {...props} />);
    expect(render({scanningImage: true})).toContain('data-icon="image-scanning"');
    expect(render({scanningImage: true, content: "答复"})).not.toContain("正在理解图片");
    expect(render({webSearchStatus: "searching", scanningImage: true})).not.toMatch(/正在思考|正在理解图片|正在准备回复/);
    expect(render({webSearchStatus: "completed"})).toContain("正在思考");
    expect(render({scanningImage: true, status: "cancelled"})).not.toContain("正在理解图片");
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

it("输入面板采用本轮最新宿主快照，包括撤销至零的情况", () => {
  const first = { ...call, changeSummary: { files: 2, added: 4, removed: 1, uncounted: 0 } };
  const undone = { ...call, id: "undo", changeSummary: { files: 0, added: 0, removed: 0, uncounted: 0 } };
  const html = renderToStaticMarkup(<AgentFileChanges calls={[first, call]} />);
  expect(html).toContain("2 个文件已变更");
  expect(html).toContain(">+4<");
  expect(html).toContain(">-1<");
  expect(renderToStaticMarkup(<AgentFileChanges calls={[first, undone]} />)).toContain("0 个文件已变更");
  expect(renderToStaticMarkup(<AgentFileChanges calls={[call]} />)).toBe("");
});
