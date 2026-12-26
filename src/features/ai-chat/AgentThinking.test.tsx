import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { AgentToolCall } from "../../lib/ipc/bindings";

vi.mock("../../components/ai-elements", () => ({
  MessageResponse: ({ children, isAnimating }: { children: ReactNode; isAnimating: boolean }) =>
    <div data-streaming={isAnimating}>{children}</div>,
  Shimmer: ({ children }: { children: ReactNode }) => <span data-shimmer="true">{children}</span>,
}));

import { appendReasoning, planningLabel, reasoningBoundary } from "./reasoning-stream";
import { AgentTodoProgress } from "./AgentTodoProgress";
import { AgentExecution, isGptModel, ReasoningText } from "./AgentThinking";
import { AgentFileChanges } from "./AgentDiffPopover";

const call: AgentToolCall = {
  id: "call", name: "create_scheduled_task", arguments: "{}", status: "completed",
  output: "result", textOffsetUtf16: 4, startedAtMs: null, durationMs: 10,
};

it("GPT 草稿替换思考状态，空草稿回退，完成后不显示草稿", () => {
  expect(isGptModel("proxy/ChatGPT-5")).toBe(true);
  expect(isGptModel("deepseek-v4")).toBe(false);
  const view = (draft: string, completed = false) => renderToStaticMarkup(
    <AgentExecution calls={[]} draft={draft} content={completed ? "完成" : ""} status={completed ? "completed" : "streaming"} />);
  expect(view("规划步骤")).toContain("规划步骤");
  expect(view("规划步骤")).not.toContain("正在思考");
  expect(view(" ")).toContain("正在思考");
  expect(view("规划步骤", true)).not.toContain("规划步骤");
});

it("推理详情无需展开即可读", () => {
  const html = renderToStaticMarkup(<ReasoningText draft={false} text="推理详情" />);
  expect(html).not.toContain("aria-expanded");
  expect(html).toContain("推理详情");
});

describe("Agent 文本展示顺序", () => {
  it("keeps the active indicator and streaming text below a steering input", () => {
    const prefix = renderToStaticMarkup(<AgentExecution segment="beforeSteering" calls={[]} content="已经输出" status="streaming" />);
    expect(prefix).toContain("已经输出");
    expect(prefix).toContain('data-streaming="false"');
    expect(prefix).not.toContain("正在思考");
    const next = renderToStaticMarkup(<AgentExecution segment="afterSteering" calls={[]} content="" status="streaming" />);
    expect(next).toContain("正在思考");
    const output = renderToStaticMarkup(<AgentExecution segment="afterSteering" calls={[]} content="后续输出" status="streaming" />);
    expect(output).toContain('data-streaming="true"');
  });

  it("并行子智能体各显示一个大理石头像、任务及运行状态", () => {
    const seeds = ["1375bf37a862eecc07871fe0f4cdaa", "ffab145721a492fa748acbddf01d26"];
    const calls = ["researcher", "verifier"].map((role, index): AgentToolCall => ({
      ...call, id: "subagent:" + seeds[index]?.padEnd(64, "a"), name: "task", status: index === 0 ? "running" : "completed",
      arguments: JSON.stringify({ subagent_type: role, description: index === 0 ? "查找来源" : "核对结果" }),
    }));
    const html = renderToStaticMarkup(<AgentExecution calls={calls} content="" status="streaming" />);
    expect(html.match(/class="ai-chat-agent-tool__avatar"/g)).toHaveLength(2);
    expect(html).toContain("调研子智能体 · 查找来源");
    expect(html).toContain("复核子智能体 · 核对结果");
    expect(html).toContain('data-status="running">执行中');
    expect(html).toContain('data-status="completed">已完成');
    const paletteValues = (markup: string) => [...markup.matchAll(/--ai-chat-subagent-avatar-color-[1-5]:(#[0-9a-f]{6})/g)]
      .map(match => match[1]);
    expect(paletteValues(html)).toEqual(seeds.flatMap(seed => seed.match(/.{6}/g)?.map(color => "#" + color) ?? []));
    const paused = renderToStaticMarkup(<AgentExecution calls={calls} content="" status="streaming" taskStatus="paused" />);
    expect(paused).toContain("Agent 已暂停");
    expect(paletteValues(paused)).toEqual(paletteValues(html));
    expect(paused).not.toContain('data-shimmer="true"');
  });

  it("流式生成和回放时都将计划正文交给 Markdown 渲染", () => {
    const content = "<proposed_plan>\n# 项目计划\n\n## 概述\n规划内容\n</proposed_plan>";
    for (const status of ["streaming", "completed"] as const) {
      const html = renderToStaticMarkup(<AgentExecution calls={[]} content={content} status={status} />);
      expect(html).toContain("# 项目计划");
      expect(html).toContain("## 概述");
      expect(html).not.toContain("proposed_plan");
    }
  });

  it("待办调用不截断正文，也不作为工具行显示", () => {
    const planning = { ...call, name: "write_todos", status: "running" as const };
    const html = renderToStaticMarkup(<AgentExecution calls={[planning]} content="过程说明后续正文" status="streaming" />);
    expect(html).toContain("过程说明后续正文");
    expect(html).not.toContain("ai-chat-agent-tool__trigger");
    expect(html).not.toContain("本轮待办");
    const mixed = renderToStaticMarkup(<AgentExecution calls={[planning, call]} content="过程说明后续正文" status="streaming" />);
    expect(mixed.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(1);
    expect(mixed).toContain("创建定时任务");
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
    const partial = renderToStaticMarkup(<AgentTodoProgress running={false} settled todos={[
      { content: "等浏览器验收", status: "pending" },
      { content: "接口已核对", status: "completed" },
    ]} />);
    expect(partial).toContain("1/2");
    expect(partial).toContain("待处理，等浏览器验收");
    expect(partial).not.toContain("is-spinning");
    expect(renderToStaticMarkup(<AgentTodoProgress running todos={[]} />)).toBe("");
  });
  it("重连序号来自任务事件，终态清除 Wi-Fi 提示", () => {
    const view = (status: "streaming" | "failed", attempt: number) =>
      renderToStaticMarkup(<AgentExecution calls={[]} content="" status={status} reconnectAttempt={attempt} />);
    for (const attempt of [1, 5]) {
      expect(view("streaming", attempt)).toContain(`正在重连（第 ${attempt} 次）`);
      expect(view("streaming", attempt)).toContain("lucide-wifi");
      expect(view("streaming", attempt)).not.toContain("正在思考");
    }
    expect(view("failed", 5)).not.toContain("正在重连");
  });
  it("简洁模式以正文为界，各段仅显示最近的工具", () => {
    const calls: AgentToolCall[] = [
      call,
      { ...call, id: "cmd", name: "execute", arguments: '{"command":"pwd"}' },
      { ...call, id: "next", name: "web_search", textOffsetUtf16: 8, status: "running" },
    ];
    const html = renderToStaticMarkup(<AgentExecution display="compact" calls={calls} content="先查🔎然后搜索" status="streaming" />);
    expect(html.match(/data-compact="true"/g)).toHaveLength(2);
    expect(html.match(/aria-expanded="false"/g)).toHaveLength(2);
    expect(html).toMatch(/先查🔎.*?运行命令.*?pwd.*?然后搜索.*?正在搜索网页/s);
    expect(html).not.toContain("查询日期时间");
  });

  it("简洁模式直接显示单条 Shell 命令和 Skill 操作", () => {
    const terminal = { ...call, id: "command", name: "execute", arguments: '{"runtime":"windows-powershell","command":"Get-Date"}' };
    const script = { ...call, id: "skill", name: "skills",
      arguments: '{"request":{"action":"run","id":"project/report","script":"scripts/make.py","args":["a b"]}}',
      output: '{"skillId":"project/report","scriptPath":"/skills/aabb/scripts/make.py"}',
    };
    const view = (calls: AgentToolCall[]) =>
      renderToStaticMarkup(<AgentExecution display="compact" calls={calls} content="" status="streaming" />);
    expect(view([terminal])).toMatch(/运行命令.*?Get-Date/s);
    expect(view([terminal])).not.toContain("PowerShell");
    expect(view([terminal]).match(/aria-expanded="false"/g)).toHaveLength(1);
    expect(view([script])).toMatch(/report · 运行命令.*?\/usr\/bin\/python3 -- \/skills\/aabb\/scripts\/make.py.*?a b/s);
    expect(view([script]).match(/aria-expanded="false"/g)).toHaveLength(1);
  });

  it("简洁模式把同一正文边界的命令、读取与 Skill 操作折叠到一行", () => {
    const content = "先核对现有进度";
    const base = { ...call, textOffsetUtf16: content.length };
    const calls: AgentToolCall[] = [
      { ...base, id: "setup", name: "execute", arguments: '{"command":"python3 --version"}' },
      { ...base, id: "load", name: "skills", arguments: '{"request":{"action":"activate","id":"ego-browser"}}' },
      { ...base, id: "read", name: "read_file", arguments: '{"file_path":"/project/app.js"}' },
      { ...base, id: "doctor", name: "skills", arguments: '{"request":{"action":"doctor","id":"ego-browser"}}' },
      { ...base, id: "probe", name: "execute", arguments: '{"command":"command -v ego-browser"}' },
    ];
    for (const status of ["streaming", "failed"] as const) {
      const html = renderToStaticMarkup(<AgentExecution display="compact" calls={calls} content={content} status={status} />);
      expect(html.match(/aria-expanded="false"/g)).toHaveLength(1);
      expect(html).toMatch(/先核对现有进度.*?运行命令.*?command -v ego-browser/s);
      expect(html).not.toMatch(/python3 --version|加载 Skill|读取 app\.js|诊断 Skill/);
    }
    const detailed = renderToStaticMarkup(<AgentExecution display="detailed" calls={calls} content={content} status="streaming" />);
    expect(detailed.match(/aria-expanded="false"/g)).toHaveLength(5);
    expect(detailed).toMatch(/python3 --version.*?加载 Skill.*?读取 app\.js.*?诊断 Skill.*?command -v ego-browser/s);
  });

  it("简洁模式优先显示最近仍在执行的调用，任务状态独立显示在工具行下方", () => {
    const first = { ...call, status: "running" as const };
    const second = { ...first, id: "next", name: "web_search" };
    const last = { ...call, id: "done", name: "execute" };
    const view = (calls: AgentToolCall[], props: Partial<React.ComponentProps<typeof AgentExecution>> = {}) =>
      renderToStaticMarkup(<AgentExecution display="compact" calls={calls} content="" status="streaming" {...props} />);
    expect(view([first, second, last])).toContain("正在搜索网页");
    for (const [props, label] of [
      [{ taskStatus: "paused" }, "Agent 已暂停"],
      [{ reconnectAttempt: 2 }, "正在重连"],
      [{ status: "cancelled" }, "任务已终止"],
      [{ status: "failed" }, "本轮已暂停"],
    ] as const) {
      const html = view([call, last], props);
      expect(html.match(/<button/g)).toHaveLength(1);
      const [row, after] = html.split("</button>");
      expect(row).toContain("运行命令");
      expect(row).not.toContain(label);
      expect(row).not.toMatch(/lucide-(circle-pause|circle-stop|circle-x|wifi)/u);
      expect(after).toContain(label);
      expect(after).not.toContain("lucide-circle-x");
      expect(after).toContain('role="status"');
    }
    expect(view([])).not.toContain("<button");
  });

  it("主会话由消息工具栏显示继续提示，执行过程不重复显示终止或暂停", () => {
    for (const display of ["compact", "detailed"] as const) {
      for (const status of ["cancelled", "failed"] as const) {
        const html = renderToStaticMarkup(
          <AgentExecution display={display} calls={[call]} content="调用之前调用之后" status={status} terminalStatusInToolbar />,
        );
        expect(html).toMatch(/调用之前.*创建定时任务.*调用之后/s);
        expect(html).not.toMatch(/任务已终止|本轮已暂停|已暂停，可继续/);
      }
    }
  });

  it("简洁模式的思考提示独立位于工具行下方，新工具开始或正文继续时消失", () => {
    const view = (calls: AgentToolCall[], content: string) =>
      renderToStaticMarkup(<AgentExecution display="compact" calls={calls} content={content} status="streaming" />);
    const afterTools = view([call], "先做检查");
    expect(afterTools.match(/<button/g)).toHaveLength(1);
    expect(afterTools.match(/正在思考/g)).toHaveLength(1);
    expect(afterTools).toMatch(/创建定时任务.*?<\/button>.*?<\/div><span class="ai-chat-agent-current-stage" data-status="thinking"/s);
    const next: AgentToolCall = { ...call, id: "next", name: "web_search", status: "running" };
    expect(view([call, next], "先做检查")).not.toContain("正在思考");
    expect(view([call], "先做检查接着输出")).not.toContain("正在思考");
  });

  it("连续输出的文字保持原有顺序且不显示正在思考", () => {
    const html = renderToStaticMarkup(
      <AgentExecution calls={[call]} content="过程说明最新输出" status="streaming" />,
    );
    expect(html).toContain("过程说明");
    expect(html.indexOf("最新输出")).toBeGreaterThan(html.indexOf("查询日期时间"));
    expect(html).not.toContain("正在思考");
  });

  it.each([
    ["mcp__search__lookup", "{}", "search MCP · lookup"],
    ["selected_mcp", '{"request":{"target":"mcp__Exa_MCP_dee0__web_search_exa_ee5e","input":{}}}', "Exa MCP · web_search_exa"],
  ])("MCP 调用 %s 显示服务和工具名称，结束后停止闪光", (name, args, label) => {
    const active = { ...call, name, arguments: args, status: "running" as const };
    const html = renderToStaticMarkup(<AgentExecution calls={[active]} content="" status="streaming" />);
    expect(html).toContain(`data-shimmer="true">正在调用 ${label}`);
    expect(html).not.toContain("正在思考");
    const completed = renderToStaticMarkup(<AgentExecution calls={[{ ...active, status: "completed" }]} content="结果" status="completed" />);
    expect(completed).not.toContain('data-shimmer="true"');
  });

  it("运行中按时间交错显示说明、重复工具、命令与末段回复", () => {
    const firstText = "先查🔎配置";
    const nextText = "找到配置，接着验证";
    const content = firstText + nextText + "验证结束";
    const calls = [
      { ...call, name: "mcp__search__lookup", textOffsetUtf16: firstText.length },
      { ...call, id: "cmd", name: "execute", textOffsetUtf16: firstText.length, arguments: '{"runtime":"windows-pwsh","command":"Get-Date"}' },
      { ...call, id: "again", name: "mcp__search__lookup", textOffsetUtf16: firstText.length + nextText.length },
    ];
    const html = renderToStaticMarkup(<AgentExecution calls={calls} content={content} status="streaming" />);
    expect(html).toMatch(/先查🔎配置.*?search MCP · lookup.*?运行命令.*?Get-Date.*?找到配置，接着验证.*?search MCP · lookup.*?验证结束/s);
    expect(html.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(3);
    expect(html).toContain('data-streaming="false">先查🔎配置');
    expect(html).toContain('data-streaming="true">验证结束');
    expect(html).not.toContain("开始调用 search");
  });

  it("折叠标题只显示动作和文件名，不追加失败记录", () => {
    const calls: AgentToolCall[] = [
      call, { ...call, id: "time2", status: "failed" },
      { ...call, id: "edit1", name: "edit_file", arguments: '{"path":"1.py"}' },
      { ...call, id: "edit2", name: "edit_file", arguments: '{"path":"2.html"}' },
      { ...call, id: "time3" },
    ];
    const html = renderToStaticMarkup(<AgentExecution calls={calls} content="" status="streaming" />);
    expect(html.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(3);
    expect(html).not.toContain("有失败记录");
    expect(html).toContain(">编辑 1.py、2.html<");
    expect(html).toContain(">创建定时任务<");
    expect(html).not.toMatch(/[×x]\s*\d|\d+\s*项/);
  });

  it("收起的命令组在运行时显示当前命令，结束后保留最近命令的单行预览", () => {
    const shell = (id: string, command: string, status: AgentToolCall["status"]): AgentToolCall => ({
      ...call, id, name: "execute", status, arguments: JSON.stringify({ command }),
    });
    const first = shell("first", "printf 'first'", "completed");
    const second = shell("second", "pwd\r\nprintf 'second'", "running");
    const third = shell("third", "echo newest", "completed");
    const active = renderToStaticMarkup(<AgentExecution calls={[first, second, third]} content="" status="streaming" />);
    expect(active).toContain("正在运行命令");
    expect(active).toContain("data-command=\"summary\"");
    expect(active).toContain('dir="ltr">pwd printf &#x27;second&#x27;</code>');
    expect(active).not.toContain("newest");
    expect(active.match(/ai-chat-agent-tool__trigger/g)).toHaveLength(1);
    const continued = renderToStaticMarkup(
      <AgentExecution calls={[first, { ...second, status: "completed" }, third]} content="" status="streaming" />,
    );
    expect(continued).toContain('dir="ltr">echo newest</code>');
    expect(continued).not.toContain("正在运行命令");
  });

  it("命令摘要包含 heredoc 正文并保持单行", () => {
    const command = "python3 - <<'PY'\nimport os\nprint(os.getcwd())\nPY";
    const html = renderToStaticMarkup(<AgentExecution calls={[{
      ...call, name: "execute", arguments: JSON.stringify({ command, timeoutMs: 1000 }),
    }]} content="" status="streaming" />);
    expect(html).toContain('dir="ltr">python3 - &lt;&lt;&#x27;PY&#x27; import os print(os.getcwd()) PY</code>');
  });

  it("执行中显示已处理，终态与历史回放显示用时", () => {
    const start = Date.parse("2026-12-01T12:00:00Z");
    vi.spyOn(Date, "now").mockReturnValue(start + 9000);
    try {
      const render = (status: "streaming" | "completed" | "failed" | "cancelled") => renderToStaticMarkup(
        <AgentExecution calls={[call]} content="结果" status={status} createdAt={new Date(start).toISOString()}
          updatedAt={new Date(start + 6000).toISOString()} />,
      );
      expect(render("streaming")).toContain(">已处理 9秒<");
      for (const status of ["completed", "failed", "cancelled"] as const) {
        expect(render(status)).toContain(">用时 6秒<");
      }
      expect(render("completed")).toContain('aria-label="用时 6秒，执行过程"');
    } finally {
      vi.restoreAllMocks();
    }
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
    expect(active).toContain("运行命令");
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

  it("成功后过程默认收起，仅直接显示最终回复", () => {
    const html = renderToStaticMarkup(
      <AgentExecution calls={[call]} content="过程说明最终回复" status="completed" />,
    );
    expect(html).not.toContain("过程说明");
    expect(html).toContain("最终回复");
    expect(html).toContain("执行过程");
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toMatch(/正在思考|ai-chat-agent-tool__trigger/);
  });

  it("没有步骤的成功回复直接显示正文，取消或失败保留已输出的部分", () => {
    const reply = renderToStaticMarkup(<AgentExecution calls={[]} content="直接回复" status="completed" />);
    expect(reply).toContain("直接回复");
    expect(reply).not.toContain("ai-chat-agent-thinking__summary");
    for (const status of ["cancelled", "failed"] as const) {
      const partial = renderToStaticMarkup(<AgentExecution calls={[call]} content="过程说明部分输出" status={status} />);
      expect(partial).toContain("过程说明");
      expect(partial).toContain("部分输出");
      expect(partial).not.toContain("ai-chat-agent-thinking__summary");
    }
  });
});

it("输入面板采用本轮最新宿主快照，包括撤销至零的情况", () => {
  const first = { ...call, changeSummary: { files: 2, added: 4, removed: 1, uncounted: 0, imageCount: 0, projectOnly: true } };
  const undone = { ...call, id: "undo", changeSummary: { files: 0, added: 0, removed: 0, uncounted: 0 } };
  const renderChanges = (calls: typeof call[]) =>
    renderToStaticMarkup(<QueryClientProvider client={new QueryClient()}>
      <AgentFileChanges conversationId="chat" messageId="reply" calls={calls} />
    </QueryClientProvider>);
  const html = renderChanges([first, call]);
  expect(html).toContain('aria-label="查看本轮代码差异，2 个文件已变更，新增 4 行，删除 1 行"');
  expect(html.replace(/<[^>]+>/g, "")).toBe("2 个文件已变更+4-1");
  expect(html).toContain('aria-expanded="false"');
  expect(html).toContain(">+4<");
  expect(html).toContain(">-1<");
  const empty = renderChanges([first, undone]);
  expect(empty).toBe("");
  for (const [added, removed, text] of [[3, 0, "+3"], [0, 2, "-2"], [0, 0, ""]] as const) {
    const rendered = renderChanges([{ ...first, changeSummary: { ...first.changeSummary, added, removed } }]);
    expect(rendered.replace(/<[^>]+>/g, "")).toBe("2 个文件已变更" + text);
    expect(rendered).not.toMatch(/(?:新增|删除) 0 行/);
  }
  expect(renderChanges([call])).toBe("");
  expect(renderChanges([{ ...call, changeSummary: { ...undone.changeSummary, imageCount: 2 } }])).toBe("");
});

it("生成中与完成态直接显示多行思考，位置在用时下方", () => {
  for (const status of ["streaming", "completed"] as const) {
    const html = renderToStaticMarkup(<AgentExecution calls={[]} content=""
      startedAt={Date.now() - 1000} updatedAt={new Date().toISOString()}
      reasoning={"第一行\n第二行推理详情"} status={status} />);
    expect(html).toContain(status === "streaming" ? "已处理" : "用时");
    expect(html.indexOf("第一行")).toBeGreaterThan(html.indexOf(status === "streaming" ? "已处理" : "用时"));
    expect(html).toContain("第一行\n第二行推理详情");
    expect(html).not.toContain(">正在思考<");
    expect(html).not.toContain("data-marquee");
  }
  expect(renderToStaticMarkup(<ReasoningText draft text="正在规划步骤" />)).toContain("正在规划步骤");
});

it("多段思考按工具与正文边界分开逐段展示，不堆积为一个折叠块", () => {
  const first = appendReasoning(undefined, "第一段思考", false, { toolCount: 0, textOffsetUtf16: 0 });
  const afterFirst = reasoningBoundary(first);
  const second = appendReasoning(afterFirst, "第二段思考", false, { toolCount: 1, textOffsetUtf16: 0 });
  expect(second.raw).toBe("第一段思考第二段思考");
  expect(second.segments).toEqual([
    { id: "r-0", raw: "第一段思考", toolCount: 0, textOffsetUtf16: 0 },
    { id: "r-1", raw: "第二段思考", toolCount: 1, textOffsetUtf16: 0 },
  ]);
  const toolCall: AgentToolCall = { ...call, id: "tool-1", textOffsetUtf16: 0 };
  const html = renderToStaticMarkup(
    <AgentExecution
      calls={[toolCall]}
      content=""
      status="streaming"
      reasoning={second.raw}
      reasoningSegments={second.segments}
    />,
  );
  expect(html.indexOf("第一段思考")).toBeLessThan(html.indexOf("创建定时任务"));
  expect(html.indexOf("第二段思考")).toBeGreaterThan(html.indexOf("创建定时任务"));
  expect(html).not.toContain(">正在思考<");
});

it("规划跨正文与工具保留，下一段替换，隐藏加粗符号并保留闪光", () => {
  const first = appendReasoning(appendReasoning(undefined, "*", true), "*读文件**", true);
  const held = reasoningBoundary(first);
  const html = renderToStaticMarkup(<AgentExecution calls={[{ ...call, status: "running" }]}
    draft={held?.raw} content="进度" status="streaming" />);
  expect(html).toContain('data-shimmer="true">读文件');
  expect(html).not.toContain("**");
  expect(appendReasoning(held, "  ", true)).toBe(held);
  const opening = appendReasoning(appendReasoning(held, "*", true), "*", true);
  expect(planningLabel(opening.raw)).toBe("读文件");
  expect(planningLabel(appendReasoning(opening, "下一步**", true).raw)).toBe("下一步");
  expect(appendReasoning(held, "检查", true).raw).toBe("检查");
  expect(planningLabel("**读文件**\n\n**检查**")).toBe("检查");
  expect(planningLabel("**读文件****检查**")).toBe("检查");
  expect(appendReasoning(reasoningBoundary(appendReasoning(undefined, "一", false)), "二", false).raw).toBe("一二");
});

it("SSH 参数生成只显示临时进度，不创建工具记录或改写思考内容", () => {
  const render = (props: Partial<React.ComponentProps<typeof AgentExecution>>) => renderToStaticMarkup(
    <AgentExecution calls={[]} content="" draft="原计划" preparingSsh status="streaming" {...props} />);
  for (const display of ["compact", "detailed"] as const) {
    const active = render({ display });
    expect(active).toContain("正在准备 SSH 命令");
    expect(active).not.toMatch(/正在思考|原计划|ai-chat-agent-tool__trigger/);
    expect(render({ display, preparingSsh: false })).toContain("原计划");
    expect(render({ display, status: "completed" })).not.toContain("正在准备 SSH 命令");
    expect(render({ display, status: "cancelled" })).not.toContain("正在准备 SSH 命令");
    expect(render({ display, taskStatus: "paused" })).not.toContain("正在准备 SSH 命令");
    expect(render({ display, segment: "beforeSteering" })).not.toContain("正在准备 SSH 命令");
  }
});
