import { describe, expect, it } from "vitest";

import type { AgentToolCall } from "../../lib/ipc/bindings";
import {
  agentToolStageLabel,
  groupAgentExecutionStages,
  formatToolPayload,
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

describe("Agent 执行链路", () => {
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
    expect(groupAgentExecutionStages(layout.stages).map((stage) => stage.kind))
      .toEqual(["text", "calls", "text", "calls", "text"]);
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

  it("没有工具事件时只展示唯一一条正在思考", () => {
    expect(buildAgentExecutionStages([], "streaming")).toEqual([
      { kind: "current", state: "thinking" },
    ]);
  });

  it("工具开始后原位替换正在思考，不保留重复占位", () => {
    const stages = buildAgentExecutionStages([toolCall("one", "running")], "streaming");
    expect(stages.map((stage) => stage.kind)).toEqual(["tool"]);
  });

  it("工具结束后保留实际记录，并只追加一个后续思考状态", () => {
    const stages = buildAgentExecutionStages([
      toolCall("one", "completed"),
      toolCall("two", "failed"),
    ], "streaming");
    expect(stages.filter((stage) => stage.kind === "tool")).toHaveLength(2);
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
    expect(agentToolStageLabel(call, presentAgentTool(call.name))).toBe("加载了 日期时间查询");
    expect(buildAgentExecutionStages([call, { ...call, id: "two" }], "completed"))
      .toHaveLength(2);
  });

  it("识别 MCP 工具命名并生成集成说明", () => {
    const call = toolCall("one", "completed", "mcp__github_a31f__search_issues_09de");
    const presentation = presentAgentTool(call.name);
    expect(presentation).toEqual({
      kind: "mcp",
      integrationName: "github",
      toolName: "search issues",
    });
    expect(agentToolStageLabel(call, presentation)).toBe(
      "已使用 github 集成的 search issues",
    );
  });

  it("只在服务和工具都带内部哈希时隐藏后缀", () => {
    expect(presentAgentTool("mcp__github__search_issues")).toEqual({
      kind: "mcp",
      integrationName: "github",
      toolName: "search issues",
    });
    expect(presentAgentTool("mcp:github_dead:search_dead")).toEqual({
      kind: "mcp",
      integrationName: "github dead",
      toolName: "search dead",
    });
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


describe("工具调用分层合并", () => {
  it("按 MCP 和同名工具合并，保留每次调用的状态和参数", () => {
    const calls = [
      toolCall("a", "completed", "mcp__memory__search"),
      toolCall("b", "failed", "mcp__memory__read"),
      toolCall("c", "running", "mcp__memory__search"),
      toolCall("d", "completed", "mcp__github__search"),
    ];
    const rows = groupAgentExecutionStages(buildAgentExecutionStages(calls, "streaming"));
    expect(rows).toHaveLength(2);
    const first = rows[0];
    expect(first?.kind).toBe("calls");
    if (first?.kind !== "calls") throw new Error("Expected call group");
    expect(first.count).toBe(3);
    expect(first.tools).toHaveLength(2);
    expect(first.tools[0]?.stages.map((stage) => stage.call)).toEqual([calls[0], calls[2]]);
  });

  it("普通工具重复调用合并，但不跨越解释文字", () => {
    const calls = [toolCall("a", "completed"), toolCall("b", "completed")];
    const grouped = groupAgentExecutionStages(buildAgentExecutionStages(calls, "completed"));
    expect(grouped).toHaveLength(1);
    expect(grouped[0]).toMatchObject({ integrationName: null, count: 2 });
    const layout = buildAgentExecutionLayout([
      calls[0]!, { ...calls[1]!, textOffsetUtf16: 2 },
    ], "说明结果", "completed");
    expect(groupAgentExecutionStages(layout.stages).map((row) => row.kind))
      .toEqual(["calls", "text", "calls"]);
    expect(layout.result).toBe("结果");
  });

  it("显示名称相同的不同 MCP 实例保持独立", () => {
    const rows = groupAgentExecutionStages(buildAgentExecutionStages([
      toolCall("a", "completed", "mcp__memory_abcd__search_1234"),
      toolCall("b", "completed", "mcp__memory_efab__search_1234"),
    ], "completed"));
    expect(rows).toHaveLength(2);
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
