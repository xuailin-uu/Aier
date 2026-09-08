import { describe, expect, it } from "vitest";

import type { AgentToolCall } from "../../lib/ipc/bindings";
import {
  agentToolStageLabel,
  buildAgentExecutionStages,
  presentAgentTool,
} from "./agent-execution-model";

function toolCall(
  id: string,
  status: AgentToolCall["status"],
  name = "current_datetime",
): AgentToolCall {
  return { id, name, arguments: "{}", status, output: status === "running" ? null : "result" };
}

describe("Agent 执行链路", () => {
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
    const call = toolCall("one", "completed", "mcp__github__search_issues");
    const presentation = presentAgentTool(call.name);
    expect(presentation).toEqual({
      kind: "mcp",
      integrationName: "github",
      toolName: "search issues",
    });
    expect(agentToolStageLabel(call, presentation)).toBe(
      "已使用 github MCP 集成的 search issues",
    );
  });
});
