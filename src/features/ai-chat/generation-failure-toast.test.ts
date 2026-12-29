import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { error, warning } = vi.hoisted(() => ({
  error: vi.fn(),
  warning: vi.fn(),
}));

vi.mock("sonner", () => ({
  Toaster: () => null,
  toast: { error, warning },
}));

import {
  aiTextGenerationFailurePresentation,
  isAgentStartInterruption,
  showAiTextGenerationFailureToast,
  messageFailureReason,
} from "./generation-failure-toast";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");

describe("AI 文本生成失败 Toast", () => {
  beforeEach(() => {
    error.mockReset();
    warning.mockReset();
  });

  it("Agent 启动中断保留继续入口，配置、鉴权和附件校验沿用具体错误提示", () => {
    for (const code of [undefined, "ai.agent_runtime_interrupted", "ai.agent_generation_failed", "ai.network_failed",
      "ai.provider_stream_failed", "ipc.unexpected_error", "ai.chat_task_active"]) {
      expect(isAgentStartInterruption(code)).toBe(true);
    }
    for (const code of ["ai.agent_invalid_request", "ai.authentication_failed", "ai.model_not_found",
      "ai.attachment_not_found", "ai.agent_tool_not_allowed", "mcp_plugin.auth_required"]) {
      expect(isAgentStartInterruption(code)).toBe(false);
    }
  });

  it("消息优先显示已保存的失败说明，并兼容只有错误码的历史记录", () => {
    expect(messageFailureReason("ai.insufficient_quota", "第 6 次模型调用失败：额度不足（HTTP 429）"))
      .toBe("第 6 次模型调用失败：额度不足（HTTP 429）");
    expect(messageFailureReason("ai.agent_frame_too_large", null)).toBe("Agent 单条通信消息过大");
    expect(messageFailureReason("ai.agent_output_limit", null)).toBe("模型达到输出上限");
    expect(messageFailureReason("ai.agent_missing_end", null)).toBe("模型响应缺少结束标记");
    expect(messageFailureReason("ai.agent_continuation_mismatch", null)).toBe("模型续写未能衔接");
    expect(messageFailureReason("ai.agent_step_limit", null)).toBe("Agent 已达到执行步数上限");
    expect(messageFailureReason("ai.agent_tool_arguments_too_large", null)).toBe("工具调用参数超过 2 MiB");
    expect(messageFailureReason("ai.agent_generation_failed", null)).toContain("具体原因未知");
    expect(messageFailureReason("ai.network_failed", "Agent 执行失败")).toBe("模型服务连接失败");
    expect(messageFailureReason("ai.network_failed", "AI 回复生成失败。")).toBe("模型服务连接失败");
    expect(messageFailureReason(null, null)).toContain("具体原因未记录");
    expect(messageFailureReason("ai.unknown_fixture_code", null)).toBe("本轮回复已中断");
  });

  it("知识库配置、模型失败和失效证据分别提示原因，保留宿主给出的可重试状态", () => {
    for (const [code, title] of [
      ["knowledge.document.search_scope", "所选知识库不可用"],
      ["knowledge.document.rerank_required", "需要指定重排模型"],
      ["knowledge.document.rerank_unreachable", "无法连接重排模型"],
      ["knowledge.document.evidence_stale", "知识库证据已失效"],
      ["knowledge.document.search_failed", "知识库检索失败"],
    ] as const) {
      expect(aiTextGenerationFailurePresentation({ code, message: "", retryable: false })).toEqual({ title, tone: "error" });
      expect(aiTextGenerationFailurePresentation({ code, message: "", retryable: true })).toEqual({ title, tone: "warning" });
    }
  });

  it("按可恢复原因显示不同的警告用语", () => {
    expect(aiTextGenerationFailurePresentation({
      code: "ai.rate_limited",
      message: "供应商请求频率受限",
      retryable: true,
    })).toEqual({ title: "模型请求频率受限", tone: "warning" });
    expect(aiTextGenerationFailurePresentation({
      code: "ai.stream_timeout",
      message: "等待模型响应超时",
      retryable: true,
    })).toEqual({ title: "生成响应超时", tone: "warning" });
  });

  it("可重试失败使用警告 Toast", () => {
    showAiTextGenerationFailureToast({
      code: "ai.network_failed",
      message: "无法连接模型供应商",
      retryable: true,
    });

    expect(warning).toHaveBeenCalledWith("模型服务连接失败", {
      description: "无法连接模型供应商",
    });
    expect(error).not.toHaveBeenCalled();
  });

  it("分别展示模型等待、运行时中断和工具待核对", () => {
    expect(messageFailureReason("ai.agent_todos_pending", null)).toBe("Agent 任务尚未完成");
    expect(messageFailureReason("ai.agent_model_timeout", null)).toBe("模型响应超时");
    expect(messageFailureReason("ai.agent_process_lost", null)).toBe("Agent 运行时中断");
    expect(messageFailureReason("ai.agent_operation_uncertain", null)).toBe("工具执行结果待核对");
    showAiTextGenerationFailureToast({ code: "ai.agent_model_timeout", message: "第 25 次模型调用等待超时", retryable: true });
    expect(warning).toHaveBeenCalledWith("模型响应超时", { description: "第 25 次模型调用等待超时" });
  });

  it("Agent 超时与运行时失败复用全局 Toast 的严重级别", () => {
    showAiTextGenerationFailureToast({ code: "ai.agent_timeout", message: "Agent 响应超时", retryable: true });
    expect(warning).toHaveBeenCalledWith("Agent 执行超时", { description: "Agent 响应超时" });
    showAiTextGenerationFailureToast({ code: "ai.agent_runtime_missing", message: "请安装运行时", retryable: false });
    expect(error).toHaveBeenCalledWith("Agent 运行时未安装", { description: "请安装运行时", className: "app-toast--severe" });
  });

  it("不可恢复失败使用带严重侧边条的错误 Toast", () => {
    showAiTextGenerationFailureToast({
      code: "ai.authentication_failed",
      message: "供应商鉴权失败，请检查 API Key",
      retryable: false,
    });

    expect(error).toHaveBeenCalledWith("模型鉴权失败", {
      description: "供应商鉴权失败，请检查 API Key",
      className: "app-toast--severe",
    });
    expect(warning).not.toHaveBeenCalled();
  });

  it.each([
    ["ai.attachment_total_limit", "附件总大小超过请求上限"],
    ["ai.attachment_count_limit", "图片数量超过请求上限"],
    ["ai.model_no_vision", "当前模型不支持视觉输入"],
    ["ai.image_edit_attachments_invalid", "图片编辑参考图格式不受支持"],
  ])("附件失败 %s 显示具体的 Toast", (code, title) => {
    showAiTextGenerationFailureToast({ code, message: "请调整附件后重试", retryable: true });
    expect(warning).toHaveBeenCalledWith(title, { description: "请调整附件后重试" });
  });

  it("主面板和临时对话都通过 Toast 提醒，不保留输入框警告条", () => {
    const side = readFileSync(new URL("./AiTransientSideChat.tsx", import.meta.url), "utf8");
    for (const source of [pageSource, side]) {
      expect(source).not.toMatch(/ai-chat-notice|setNotice\(/u);
      expect(source).toContain("toast.warning(");
    }
  });

  it("Agent 中断保留进度，其他文本对话仍显示失败 Toast", () => {
    expect(pageSource).toContain(
      '!failedTask.agentExecution && payload.code !== "ai.cancelled"',
    );
    expect(pageSource).toContain('generationKind === "chat"');
    expect(pageSource).toContain("showAiTextGenerationFailureToast(payload)");
    expect(pageSource).not.toContain(
      "setNotice(payload.message);\n      if (failedTask.generationKind",
    );
  });
});
