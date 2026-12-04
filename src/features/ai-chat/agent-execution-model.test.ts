import { describe, expect, it } from "vitest";

import type { AgentToolCall } from "../../lib/ipc/bindings";
import {
  formatToolPayload,
  summarizeOperations,
  buildAgentExecutionLayout,
  buildAgentExecutionStages,
  presentAgentTool,
} from "./agent-execution-model";

function toolCall(
  id: string,
  status: AgentToolCall["status"],
  name = "current_datetime",
): AgentToolCall {
  return {
    id,
    name,
    arguments: "{}",
    status,
    output: status === "running" ? null : "result",
    textOffsetUtf16: 0,
    startedAtMs: null,
    durationMs: null,
  };
}

const exaTool = "mcp__Exa_MCP_dee0__web_search_exa_ee5e";

function selectedMcp(id: string, target: string, query: string): AgentToolCall {
  return {
    ...toolCall(id, "completed", "selected_mcp"),
    arguments: JSON.stringify({ request: { target, input: { query } } }),
  };
}

describe("Agent 执行链路", () => {
  it("把交错的子工具归到各自的委派行，保持主回复边界及旧记录", () => {
    const task = (id: string, role: string, objective: string): AgentToolCall => ({
      ...toolCall(id, "completed", "task"),
      arguments: JSON.stringify({ subagent_type: role, description: objective }),
      textOffsetUtf16: 4,
    });
    const first = task("subagent:first", "researcher", "Research the evidence");
    const second = task("subagent:second", "verifier", "Verify the evidence");
    const child = (id: string, parentCallId: string) => ({
      ...toolCall(id, "completed", "read_file"), parentCallId, textOffsetUtf16: 4,
    });
    const legacy = task("legacy", "context-reader", "Old assignment");
    const layout = buildAgentExecutionLayout(
      [first, second, child("b", second.id), child("a", first.id), child("c", second.id), legacy],
      "前置说明最终答复", "completed",
    );
    expect(layout.result).toBe("最终答复");
    expect(layout.stages.map(stage => stage.kind)).toEqual(["text", "tool", "tool", "tool"]);
    expect(layout.stages.flatMap(stage => stage.kind === "tool"
      ? [[stage.call.id, stage.delegation?.tools.map(tool => tool.call.id)]] : [])).toEqual([
      [first.id, ["a"]], [second.id, ["b", "c"]], [legacy.id, undefined],
    ]);
  });

  it.each(["paused", "pausing", "cancelling"] as const)(
    "已有文本时当前状态永远排在文本之后：%s", (taskStatus) => {
      const layout = buildAgentExecutionLayout([], "已经输出的内容", "streaming", taskStatus);
      expect(layout.stages.map((stage) => stage.kind)).toEqual(["text", "current"]);
      expect(layout.stages[0]).toEqual({ kind: "text", content: "已经输出的内容" });
      expect(layout.result).toBe("");
    },
  );

  it("工具间和工具后的文本按顺序直接显示，连续输出时隐藏思考状态", () => {
    const content = "先说明\n工具后的解释\n正在回答";
    const calls = [
      { ...toolCall("one", "completed"), textOffsetUtf16: 4 },
      { ...toolCall("two", "completed"), textOffsetUtf16: 11 },
    ];
    const layout = buildAgentExecutionLayout(calls, content, "streaming");
    expect(layout.stages.map((stage) => stage.kind))
      .toEqual(["text", "tool", "text", "tool", "text"]);
    expect(layout.stages.filter((stage) => stage.kind === "text").map((stage) => stage.content).join(""))
      .toBe(content);
    expect(layout.stages.at(-1)).toEqual({ kind: "text", content: "正在回答" });
    expect(layout.result).toBe("");
  });

  it.each([undefined, "running"] as const)("纯文本持续输出时隐藏思考占位：%s", (taskStatus) => {
    for (const content of ["开始说明", "开始说明，继续输出"]) {
      expect(buildAgentExecutionLayout([], content, "streaming", taskStatus).stages)
        .toEqual([{ kind: "text", content }]);
    }
  });

  it("文本转入工具阶段后恢复等待提示，后续文字输出时再次隐藏", () => {
    const content = "查询前的说明";
    const call = { ...toolCall("one", "running"), textOffsetUtf16: content.length };
    expect(buildAgentExecutionLayout([call], content, "streaming").stages.map((stage) => stage.kind))
      .toEqual(["text", "tool"]);
    const completed = { ...call, status: "completed" as const };
    expect(buildAgentExecutionLayout([completed], content, "streaming").stages.at(-1))
      .toEqual({ kind: "current", state: "thinking" });
    expect(buildAgentExecutionLayout([completed], content + "继续说明", "streaming").stages.at(-1))
      .toEqual({ kind: "text", content: "继续说明" });
  });

  it.each(["failed", "cancelled"] as const)("%s 保留部分输出并在文字下方显示终态", (status) => {
    const layout = buildAgentExecutionLayout([toolCall("one", "completed")], "部分回复", status);
    expect(layout.stages.map((stage) => stage.kind)).toEqual(["tool", "text", "current"]);
    expect(layout.stages.at(-1)).toEqual({ kind: "current", state: status });
    expect(layout.result).toBe("");
  });

  it("工具仍运行时保留尾部文本，不插入思考占位", () => {
    const layout = buildAgentExecutionLayout([toolCall("one", "running")], "已收到文本", "streaming");
    expect(layout.stages.map((stage) => stage.kind)).toEqual(["tool", "text"]);
    expect(layout.result).toBe("");
  });

  it("收到消息后立即显示接收状态", () => {
    expect(buildAgentExecutionStages([], "streaming")).toEqual([
      { kind: "current", state: "starting" },
    ]);
  });

  it("工具开始后原位替换正在思考，不保留重复占位", () => {
    const stages = buildAgentExecutionStages([toolCall("one", "running")], "streaming");
    expect(stages.map((stage) => stage.kind)).toEqual(["tool"]);
  });

  it("检索历史证据时只显示通常的生成状态，终态只显示正文", () => {
    const pending = toolCall("evidence", "running", "read_evidence");
    expect(buildAgentExecutionStages([pending], "streaming")).toEqual([{ kind: "current", state: "thinking" }]);
    expect(buildAgentExecutionLayout([{ ...pending, status: "completed" }], "已找到依据", "completed"))
      .toEqual({ stages: [], result: "已找到依据" });
  });

  it("工具结束后保留实际记录，并只追加一个后续思考状态", () => {
    const stages = buildAgentExecutionStages([
      toolCall("one", "completed"),
      toolCall("two", "failed"),
    ], "streaming");
    expect(stages[0]).toMatchObject({ kind: "operations", tools: [{ call: { id: "one" } }, { call: { id: "two" } }] });
    expect(stages.filter(
      (stage) => stage.kind === "current" && stage.state === "thinking",
    )).toHaveLength(1);
  });

  it("任务进入终态后清除正在思考并保留失败状态", () => {
    expect(buildAgentExecutionStages([toolCall("one", "completed")], "completed"))
      .toHaveLength(1);
    expect(buildAgentExecutionStages([], "failed")).toEqual([
      { kind: "current", state: "failed" },
    ]);
    expect(buildAgentExecutionStages([], "cancelled")).toEqual([
      { kind: "current", state: "cancelled" },
    ]);
  });

  it("普通工具按实际调用次数展示加载记录", () => {
    const call = toolCall("one", "completed");
    expect(buildAgentExecutionStages([call, { ...call, id: "two" }], "completed")[0])
      .toMatchObject({ kind: "operations", tools: [{ call }, { call: { id: "two" } }] });
  });

  it("识别 MCP 工具命名并生成集成说明", () => {
    const call = toolCall("one", "completed", "mcp__github_a31f__search_issues_09de");
    const presentation = presentAgentTool(call.name);
    expect(presentation).toEqual({
      kind: "mcp",
      integrationName: "github",
      toolName: "search_issues",
    });
  });

  it("只在服务和工具都带内部哈希时隐藏后缀", () => {
    expect(presentAgentTool("mcp__github__search_issues")).toEqual({
      kind: "mcp",
      integrationName: "github",
      toolName: "search_issues",
    });
    expect(presentAgentTool("mcp:github_dead:search_dead")).toEqual({
      kind: "mcp",
      integrationName: "github dead",
      toolName: "search_dead",
    });
  });

  it("旧转发记录展示真实目标和工具参数，保留各次回执", () => {
    const first = selectedMcp("first", exaTool, "first query");
    const second = selectedMcp("second", exaTool, "second query");
    const lookup = toolCall("evidence", "completed", "read_evidence");
    const stages = buildAgentExecutionStages([first, lookup, second], "completed");
    expect(stages).toHaveLength(1);
    expect(stages[0]).toMatchObject({ kind: "operations", tools: [
      { call: first, label: "Exa MCP · web_search_exa", displayArguments: '{"query":"first query"}' },
      { call: second, label: "Exa MCP · web_search_exa", displayArguments: '{"query":"second query"}' },
    ] });
  });

  it("直调和转发共享目标身份，宿主提供的原始名称优先于别名", () => {
    const alias = "mcp__tool_dee0__look_up_ee5e";
    const mcpTool = { serviceName: "本地资料 MCP", toolName: "look-up.full_name" };
    const direct = { ...toolCall("direct", "completed", alias), mcpTool };
    const routed = { ...selectedMcp("routed", alias, "query"), mcpTool };
    const otherService = selectedMcp("other", "mcp__tool_beef__look_up_ee5e", "query");
    const stages = buildAgentExecutionStages([direct, routed, otherService], "completed");
    expect(stages.map(stage => stage.kind)).toEqual(["operations", "tool"]);
    expect(stages[0]).toMatchObject({ tools: [
      { call: direct, label: "本地资料 MCP · look-up.full_name" },
      { call: routed, label: "本地资料 MCP · look-up.full_name" },
    ] });
  });

  it("隐藏证据调用时保留它和下一次调用之间的正文顺序", () => {
    const first = selectedMcp("first", exaTool, "first query");
    const lookup = toolCall("evidence", "completed", "read_evidence");
    const second = { ...selectedMcp("second", exaTool, "second query"), textOffsetUtf16: 2 };
    const { stages, result } = buildAgentExecutionLayout([first, lookup, second], "说明结果", "completed");
    expect(stages.map(stage => stage.kind)).toEqual(["tool", "text", "tool"]);
    expect(stages[1]).toEqual({ kind: "text", content: "说明" });
    expect(result).toBe("结果");
  });

  it("按工具发生时的 UTF-16 文本位置交错执行记录并保留最终回复", () => {
    const first = { ...toolCall("one", "completed"), textOffsetUtf16: 4 };
    const second = { ...toolCall("two", "completed"), textOffsetUtf16: 9 };
    const layout = buildAgentExecutionLayout(
      [first, second],
      "先思考\n继续分析\n最终答案",
      "completed",
    );

    expect(layout.stages.map((stage) => stage.kind)).toEqual([
      "text",
      "tool",
      "text",
      "tool",
    ]);
    expect(layout.stages[0]).toEqual({ kind: "text", content: "先思考\n" });
    expect(layout.result).toBe("最终答案");
  });

  it("含代理对字符时按浏览器的 UTF-16 索引切分", () => {
    const call = { ...toolCall("one", "completed"), textOffsetUtf16: 4 };
    const layout = buildAgentExecutionLayout([call], "想🤔\n答案", "completed");

    expect(layout.stages[0]).toEqual({ kind: "text", content: "想🤔\n" });
    expect(layout.result).toBe("答案");
  });
});


describe("工具调用顺序", () => {
  it("重复调用、跨服务工具和旧记录都按首次出现顺序呈现", () => {
    const calls = [
      toolCall("a", "completed", "mcp__memory__search"),
      toolCall("b", "completed", "execute"),
      toolCall("c", "failed", "mcp__memory__read"),
      toolCall("d", "completed", "mcp__github__search"),
      toolCall("e", "completed", "mcp__memory__search"),
    ].map(call => ({ ...call, textOffsetUtf16: null }));
    const stages = buildAgentExecutionStages(calls, "completed");
    expect(stages.flatMap(stage => stage.kind === "tool" ? [stage.call] : stage.kind === "operations" ? stage.tools.map(tool => tool.call) : [])).toEqual(calls);
  });

  it("格式化 JSON 对象、数组和原始值，原样保留非 JSON 或不完整内容", () => {
    expect(formatToolPayload('{"nested":{"ok":true}}')).toEqual({
      language: "json", content: '{\n  "nested": {\n    "ok": true\n  }\n}',
    });
    expect(formatToolPayload('[1,2]').content).toBe('[\n  1,\n  2\n]');
    expect(formatToolPayload('null')).toEqual({ language: "json", content: "null" });
    for (const value of ['plain output', '{"partial":', '']) {
      expect(formatToolPayload(value)).toEqual({ language: "text", content: value });
    }
  });
});


describe("活动图标和连续命令", () => {
  it.each([
    ["ls", "{}", "list-files"], ["write_file", "{}", "edit-files"],
    ["grep", "{}", "search-files"],
    ["remember_repair", "{}", "memory"], ["update_memory", "{}", "memory"],
    ["read_file", '{"file_path":"/project/SKILL.md"}', "read-skill"],
    ["read_project_file", '{"path":"MEMORY.md"}', "memory"],
    ["read_file", '{"file_path":"photo.PNG"}', "image-scanning"], ["skill", "{}", "read-skill"],
    ["read_file", '{"file_path":"/screenshots/page.png"}', "image-scanning"],
    ["analyze_image", "{}", "image-scanning"],
    ["image_generation", "{}", "image-generation"],
    ["execute", "{}", "code-thinking"], ["run_script", "{}", "code-thinking"],
    ["execute", '{"runtime":"windows-cmd"}', "run-command"],
    ["web_search", "{}", "web-search"], ["code_interpreter", "{}", "code-thinking"],
    ["mcp__memory__search", "{}", "mcp"], ["selected_mcp", "{}", "mcp"],
    ["unknown_tool", "{", "call-tool"], ["constructor", "{}", "call-tool"],
  ])("%s 使用 %s 对应的图标", (name, args, icon) => {
    const call = { ...toolCall("a", "running", name), arguments: args };
    expect(buildAgentExecutionStages([call], "streaming")[0]).toMatchObject({ kind: "tool", icon });
  });

  it("只合并连续的相同操作，保留回执、失败状态和正文边界", () => {
    const first = toolCall("a", "completed", "execute");
    const second = toolCall("b", "failed", "execute");
    const third = { ...first, id: "c", textOffsetUtf16: 2 };
    const stages = buildAgentExecutionLayout([first, second, third], "说明", "streaming").stages;
    expect(stages.map(s => s.kind)).toEqual(["operations", "text", "tool", "current"]);
    expect(stages[0]).toMatchObject({ tools: [{ call: first }, { call: second }] });
    const legacy = [first, second].map(call => ({ ...call, textOffsetUtf16: null }));
    expect(buildAgentExecutionLayout(legacy, "旧会话正文", "completed").stages.map(s => s.kind)).toEqual(["tool", "tool"]);
    expect(buildAgentExecutionStages([first, toolCall("list", "completed", "ls"), second], "completed")
      .map(s => s.kind)).toEqual(["tool", "tool", "tool"]);
  });
});

it("按动作分开读写，仅汇总连续编辑的文件名并保留重复调用", () => {
  const files = [
    ["edit_file", "/project/1.py"], ["edit_file", "D:\\site\\2.html"],
    ["edit_file", "/project/1.py"], ["write_file", "/work/3.py"], ["read_file", "/work/3.py"],
  ];
  const stages = buildAgentExecutionStages(files.map(([name, path], i) => ({
    ...toolCall(String(i), "completed", name), arguments: JSON.stringify({ file_path: path }), output: '{"fileAction":"create"}',
  })), "completed");
  expect(stages.map(stage => stage.kind)).toEqual(["operations", "tool", "tool"]);
  expect(stages[1]).toMatchObject({ label: "创建 3.py" });
  expect(stages[2]).toMatchObject({ label: "读取 3.py" });
  const stage = stages[0];
  expect(stage?.kind).toBe("operations");
  if (stage?.kind === "operations") {
    expect(stage.tools).toHaveLength(3);
    expect(summarizeOperations(stage.tools)).toBe("编辑 1.py、2.html");
  }
});

it("覆盖已有文件时按宿主回执显示编辑，同名文件保留各自路径", () => {
  const calls = ["/project/a/io.ts", "/project/b/io.ts"].map((path, i) => ({
    ...toolCall(String(i), "completed", "write_file"),
    arguments: JSON.stringify({ path }), output: '{"fileAction":"modify"}',
  }));
  const stage = buildAgentExecutionStages(calls, "completed")[0];
  expect(stage?.kind === "operations" && summarizeOperations(stage.tools))
    .toBe("编辑 /project/a/io.ts、/project/b/io.ts");
});

it.each([
  ["grep", {}, "glob", {}],
  ["run_command", {}, "exec_command", {}],
  ["execute", { runtime: "windows-cmd" }, "execute", { runtime: "windows-pwsh" }],
  ["read_file", { path: "a.ts" }, "read_file", { path: "SKILL.md" }],
  ["mcp__alpha__list", {}, "mcp__beta__list", {}],
  ["selected_mcp", { request: { target: exaTool } }, "selected_mcp", { request: { target: "mcp__Exa_MCP_beef__web_search_exa_ee5e" } }],
  ["manage_mcp", { request: { action: "list" } }, "manage_mcp", { request: { action: "inspect" } }],
  ["manage_mcp", { request: { action: "call", tool: "alpha" } }, "manage_mcp", { request: { action: "call", tool: "beta" } }],
  ["manage_mcp", { request: { action: "setEnabled", enabled: true } }, "manage_mcp", { request: { action: "setEnabled", enabled: false } }],
  ["selected_mcp", {}, "selected_mcp", {}],
] as const)("不同的工具或操作独立展示：%s %j，%s %j", (left, leftArgs, right, rightArgs) => {
  const calls = [
    { ...toolCall("a", "completed", left), arguments: JSON.stringify(leftArgs) },
    { ...toolCall("b", "completed", right), arguments: JSON.stringify(rightArgs) },
  ];
  expect(buildAgentExecutionStages(calls, "completed").map(stage => stage.kind)).toEqual(["tool", "tool"]);
});

it("相同写入工具的创建和修改各自分组", () => {
  const calls = ["create", "create", "modify", "modify"].map((fileAction, index) => ({
    ...toolCall(String(index), "completed", "write_file"),
    arguments: JSON.stringify({ path: index + ".py" }), output: JSON.stringify({ fileAction }),
  }));
  expect(buildAgentExecutionStages(calls, "completed").map(stage =>
    stage.kind === "operations" && summarizeOperations(stage.tools))).toEqual(["创建 0.py、1.py", "编辑 2.py、3.py"]);
});
