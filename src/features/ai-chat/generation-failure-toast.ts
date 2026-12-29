import { toast } from "sonner";

import { severeToastClassName } from "../../components/ui/Sonner";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { AppCommandError, errorMessage } from "../local-terminal/ipc";

export type AiTextGenerationFailure = {
  code: string;
  message: string;
  retryable: boolean;
};

type AiTextGenerationFailurePresentation = {
  title: string;
  tone: "warning" | "error";
};

const failureTitles: Readonly<Record<string, string>> = {
  "ai.attachment_invalid_type": "附件格式不受支持",
  "ai.model_no_vision": "当前模型不支持视觉输入",
  "ai.image_edit_attachments_invalid": "图片编辑参考图格式不受支持",
  "ai.attachment_total_limit": "附件总大小超过请求上限",
  "ai.attachment_count_limit": "图片数量超过请求上限",
  "ai.attachment_too_large": "附件过大",
  "ai.attachment_not_found": "找不到附件",
  "ai.project_parent_required": "项目尚未设置本地目录",
  "ai.project_directory_invalid": "项目目录不可用",
  "ai.project_external_tool": "工具超出项目权限",
  "ai.project_config_invalid": "项目启动配置无效",
  "ai.project_io_failed": "项目文件操作失败",
  "ai.agent_memory_conflict": "记忆更新冲突",
  "ai.agent_memory_unavailable": "记忆文件不可用",
  "ai.agent_memory_project_required": "请先选择项目",
  "ai.agent_memory_read_only": "当前记忆为只读",
  "ai.agent_storage_limit": "Agent 检查点存储已满",
  "ai.agent_checkpoint_missing": "缺少任务检查点",
  "ai.agent_checkpoint_invalid": "任务检查点无法读取",
  "ai.agent_recovery_unavailable": "任务无法继续恢复",
  "ai.agent_process_lost": "Agent 运行时中断",
  "ai.agent_image_unavailable": "部分生图结果未能保存",
  "ai.agent_operation_uncertain": "工具执行结果待核对",
  "ai.agent_model_interrupted": "模型调用意外中断",
  "ai.agent_runtime_interrupted": "运行时在提交结果前中断",
  "ai.agent_runtime_missing": "Agent 运行时未安装",
  "ai.agent_runtime_failed": "Agent 运行时异常",
  "ai.agent_generation_failed": "Agent 执行中断",
  "ai.agent_frame_too_large": "Agent 单条通信消息过大",
  "ai.agent_protocol_error": "Agent 消息格式无效",
  "ai.agent_incomplete_response": "Agent 响应未完成",
  "ai.agent_output_limit": "模型达到输出上限",
  "ai.agent_missing_end": "模型响应缺少结束标记",
  "ai.agent_continuation_mismatch": "模型续写未能衔接",
  "ai.agent_empty_response": "Agent 未返回内容",
  "ai.agent_timeout": "Agent 执行超时",
  "ai.agent_model_timeout": "模型响应超时",
  "ai.agent_cleanup_timeout": "Agent 退出超时",
  "ai.agent_cleanup_failed": "Agent 资源回收失败",
  "ai.agent_busy": "Agent 任务已达到并发上限",
  "ai.agent_tool_limit": "Agent 注册的工具数量超过上限",
  "ai.agent_tool_batch_limit": "单次模型响应请求的工具调用过多",
  "ai.agent_step_limit": "Agent 已达到执行步数上限",
  "ai.agent_tool_not_allowed": "Agent 工具未注册",
  "mcp_plugin.disabled": "所选 MCP 服务已关闭",
  "mcp_plugin.not_found": "所选 MCP 服务已卸载",
  "mcp_plugin.unavailable": "MCP 服务尚未就绪",
  "mcp_plugin.operation_busy": "MCP 服务正在使用中",
  "mcp_plugin.connection_failed": "MCP 服务连接失败",
  "mcp_plugin.connection_timeout": "MCP 服务连接超时",
  "mcp_plugin.auth_required": "MCP 服务需要授权",
  "mcp_plugin.tool_discovery_failed": "MCP 工具列表读取失败",
  "mcp_plugin.tool_schema_invalid": "MCP 工具参数定义无效",
  "mcp_plugin.tool_limit": "MCP 工具数量超过上限",
  "mcp_plugin.no_tools": "MCP 服务没有可调用工具",
  "mcp_plugin.cleanup_timeout": "MCP 服务退出超时",
  "mcp_plugin.cleanup_failed": "MCP 服务资源回收失败",
  "mcp_plugin.process_cleanup_failed": "MCP 服务进程回收失败",
  "ai.agent_probe_unreachable": "无法连接链接目标",
  "ai.agent_command_network_interrupted": "命令的网络连接中断",
  "ai.task_disk_full": "WSL 任务存储空间不足",
  "ai.task_memory_exhausted": "WSL 任务超出内存上限",
  "ai.agent_dependency_timeout": "等待网络服务恢复超时",
  "ai.agent_artifact_invalid": "产物未通过校验",
  "ai.agent_todos_pending": "Agent 任务尚未完成",
  "ai.agent_no_new_evidence": "重复读取未获得新证据",
  "web_search.network_failed": "无法连接联网搜索服务",
  "web_search.timeout": "联网搜索请求超时",
  "web_search.response_read_failed": "搜索服务响应中断",
  "web_search.provider_unavailable": "搜索服务暂不可用",
  "ai.agent_invalid_request": "Agent 请求参数无效",
  "ai.security_review_project_required": "请先选择项目目录或操作目录",
  "ai.security_review_invalid_request": "代码安全审查参数无效",
  "ai.plan_mode_invalid_request": "计划模式参数无效",
  "ai.agent_tool_arguments_invalid": "工具调用参数无效",
  "ai.agent_tool_arguments_too_large": "工具调用参数超过 2 MiB",
  "ai.agent_tool_result_invalid": "工具返回格式无效",
  "ai.agent_tool_result_too_large": "工具返回结果过大",
  "ai.image_payload_too_large": "图片超过模型接口的单图限制",
  "ai.unsupported_media": "模型不支持该媒体格式",
  "ai.model_dns_failed": "模型服务域名解析失败",
  "ai.insufficient_quota": "模型服务额度不足",
  "ai.content_filtered": "模型服务已过滤内容",
  "ai.unsupported_parameter": "模型不支持请求参数",
  "ai.model_not_found": "所选模型不可用",
  "ai.authentication_failed": "模型鉴权失败",
  "ai.background_request_deferred": "模型服务繁忙",
  "ai.client_unavailable": "模型服务尚未就绪",
  "ai.context_length_exceeded": "对话内容超出上下文限制",
  "ai.current_message_too_large": "当前消息过长",
  "ai.empty_response": "模型未返回内容",
  "ai.invalid_response": "模型返回内容无效",
  "ai.network_failed": "模型服务连接失败",
  "ai.provider_stream_failed": "模型响应流中断",
  "ai.provider_unavailable": "模型服务暂时不可用",
  "ai.rate_limited": "模型请求频率受限",
  "ai.request_rejected": "模型请求未被接受",
  "ai.invalid_tool_schema": "模型不接受工具参数定义",
  "ai.unsupported_tools": "当前模型不支持工具调用",
  "ai.missing_reasoning": "模型要求补全工具调用上下文",
  "ai.oauth_reauth_required": "请重新授权模型供应商",
  "ai.response_too_large": "模型回复超出大小限制",
  "ai.stream_timeout": "生成响应超时",
  "ai.timeout": "生成请求超时",
  "knowledge.unavailable": "知识库服务不可用",
  "knowledge.document.search_scope": "所选知识库不可用",
  "knowledge.document.search_empty": "缺少知识库查询内容",
  "knowledge.document.search_count": "知识库召回数量设置冲突",
  "knowledge.document.search_weight": "混合检索权重无效",
  "knowledge.document.search_threshold": "知识库筛选阈值无效",
  "knowledge.document.embedding_required": "知识库缺少向量模型",
  "knowledge.document.rerank_required": "需要指定重排模型",
  "knowledge.document.rerank_count": "重排数量设置冲突",
  "knowledge.document.rerank_unreachable": "无法连接重排模型",
  "knowledge.document.rerank_response": "重排模型返回结果无效",
  "knowledge.document.evidence_stale": "知识库证据已失效",
  "knowledge.document.evidence_too_large": "知识库原文过大",
  "web_search.unavailable": "联网搜索不可用",
};

function fallbackFailureTitle(code: string): string {
  if (code.startsWith("knowledge.")) return "知识库检索失败";
  if (code.startsWith("mcp_plugin.")) return "MCP 服务调用失败";
  if (code.startsWith("web_search.")) return "联网搜索失败";
  if (code.includes("context_compression")) return "对话上下文处理失败";
  return "本轮回复已中断";
}

export function isAgentStartInterruption(code: string | undefined) {
  if (typeof code !== "string" || !code) return true;
  if (code.startsWith("ai.agent_")) {
    return !["ai.agent_invalid_request", "ai.agent_tool_not_allowed", "ai.agent_memory_project_required",
      "ai.agent_memory_read_only", "ai.agent_runtime_missing"].includes(code);
  }
  return code.startsWith("ipc.") || [
    "ai.chat_task_active", "ai.cancelled", "ai.network_failed", "ai.model_dns_failed", "ai.timeout", "ai.stream_timeout",
    "ai.client_unavailable", "ai.provider_unavailable", "ai.provider_stream_failed", "ai.rate_limited",
    "ai.background_request_deferred", "web_search.network_failed", "web_search.timeout", "web_search.provider_unavailable",
  ].includes(code);
}

export function messageFailureReason(code: string | null | undefined, message: string | null | undefined): string {
  const displayMessage = stripUserSkillPrefix(message ?? "");
  if (displayMessage.trim() && !/^(?:(?:Agent|智能体|任务)\s*执行失败|(?:(?:Agent|AI|智能体)\s*)?(?:回复)?生成失败)[。！!]?$/i.test(displayMessage.trim())) return displayMessage;
  if (!code) return "本轮回复已中断，具体原因未记录";
  if (code === "ai.agent_generation_failed") return "这条记录只保存了通用错误码，具体原因未知";
  return failureTitles[code] ?? fallbackFailureTitle(code);
}

export function aiTextGenerationFailurePresentation(
  failure: AiTextGenerationFailure,
): AiTextGenerationFailurePresentation {
  return {
    title: failureTitles[failure.code] ?? fallbackFailureTitle(failure.code),
    tone: failure.retryable ? "warning" : "error",
  };
}

export function showStartFailure(error: unknown) {
  if (error instanceof AppCommandError && error.detail.code === "ai.cancelled") return;
  showAiTextGenerationFailureToast(error instanceof AppCommandError
    ? error.detail : { code: "ipc.unexpected_error", message: errorMessage(error), retryable: false });
}

export function showAiTextGenerationFailureToast(failure: AiTextGenerationFailure) {
  const presentation = aiTextGenerationFailurePresentation(failure);
  const options = { description: messageFailureReason(failure.code, failure.message) };
  if (presentation.tone === "warning") {
    return toast.warning(presentation.title, options);
  }
  return toast.error(presentation.title, {
    ...options,
    className: severeToastClassName,
  });
}
