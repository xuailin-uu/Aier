import { knowledgeReceipts } from "./KnowledgeEvidence";
import { KnowledgeInfo } from "./KnowledgeInfo";
import { WebSearchCitationLinks, type Citation } from "./WebSearchSources";
import { Check, Copy, FileDiff, GitBranch, Info, RotateCcw } from "lucide-react";
import { Collapsible } from "radix-ui";

import { MessageAction, MessageActions, MessageToolbar } from "../../components/ai-elements";
import type { AiChatMessage } from "../../lib/ipc/bindings";
import { AgentDiffContent } from "./AgentDiffPopover";
import { useAgentArtifacts } from "./use-agent-artifacts";
import { aiTextGenerationFailurePresentation, messageFailureReason } from "./generation-failure-toast";
import { isInterruptedAgentReply } from "./message-cache";
import { formatMessageDateTime } from "./message-time";

const fullMessageTime = new Intl.DateTimeFormat("zh-CN", {
  dateStyle: "long",
  timeStyle: "medium",
  hourCycle: "h23",
});

type Props = {
  message: AiChatMessage;
  prompt?: AiChatMessage | undefined;
  remoteProject?: boolean;
  onOpenSources: (sources: readonly Citation[]) => void;
  latest: boolean;
  busy: boolean;
  copied: boolean;
  retranslating: boolean;
  branching: boolean;
  onBranch: () => void;
  onCopy: (text: string) => void;
  onRegenerate: () => void;
};

export function renderMessageFailure(code: string | null | undefined, reason: string) {
  const { title } = aiTextGenerationFailurePresentation({ code: code ?? "", message: reason, retryable: false });
  return (
    <span className="ai-chat-message__failure" role="status">
      <span>{title}</span>
      <Info aria-hidden="true" size={14} />
      {reason !== title && <span>{reason}</span>}
    </span>
  );
}

export function ChatMessageToolbar({ message, prompt, remoteProject, onOpenSources, latest, busy, copied, retranslating, branching, onBranch, onCopy, onRegenerate }: Props) {
  const interrupted = message.role === "assistant" && message.generationKind === "chat"
    && (message.status === "failed" || message.status === "cancelled");
  const hasResult = !!message.content || message.attachments.length > 0;
  const showActions = !message.contextCompression && (interrupted || (message.status === "completed" && hasResult));
  const finishedAssistant = message.role === "assistant" && message.status !== "streaming";
  const fileChange = useAgentArtifacts(message.conversationId, message.id, finishedAssistant ? message.toolCalls : []);
  const showDiff = fileChange && fileChange.summary.files > 0;
  if (!showActions && !finishedAssistant) return null;

  const paused = isInterruptedAgentReply(message, prompt, remoteProject);
  const failed = finishedAssistant && message.status === "failed";
  const cancelled = finishedAssistant && message.status === "cancelled";
  const userMessage = message.role === "user";
  const timestamp = userMessage ? message.createdAt : message.updatedAt;
  const timeLabel = formatMessageDateTime(timestamp);
  const timeKind = userMessage ? "发送时间" : failed || cancelled ? "结束时间" : "生成完成时间";
  const timeDescription = timeLabel ? timeKind + " " + fullMessageTime.format(new Date(timestamp)) : undefined;
  const reason = failed && !paused ? messageFailureReason(message.agentFailureCode, message.agentFailureMessage) : "";
  const text = message.content || reason;
  const image = message.generationKind === "imageGeneration";
  const translation = message.generationKind === "translation";
  const regenerate = translation ? "重新翻译" : image ? "重新生图" : "重新生成";
  const controls = (
    <div className="ai-chat-message-controls">
      {paused ? <small className="ai-chat-message__status--cancelled">{latest ? "已暂停，可继续" : "本轮已暂停"}</small>
        : failed ? renderMessageFailure(message.agentFailureCode, reason)
        : cancelled && <small className="ai-chat-message__status--cancelled">本次回复已终止</small>}
      <MessageToolbar>
        <MessageActions>
          {showActions && <MessageAction disabled={!text} label={copied ? "已复制消息" : "复制消息"}
            tooltip={copied ? "已复制" : "复制"} onClick={() => onCopy(text)}>
            {copied ? <Check size={14} /> : <Copy size={14} />}
          </MessageAction>}
          {finishedAssistant && (
            <MessageAction disabled={branching} label="创建分支聊天" tooltip="创建分支聊天" onClick={onBranch}>
              <GitBranch size={14} />
            </MessageAction>
          )}
          {showActions && message.role === "assistant" && latest && (
            <MessageAction disabled={busy || (!interrupted && (image ? !message.attachments.length : !text))}
              label={image ? "重新生成图片" : regenerate + "消息"} tooltip={regenerate} onClick={onRegenerate}>
              <RotateCcw className={retranslating ? "is-spinning" : undefined} size={14} />
            </MessageAction>
          )}
          {finishedAssistant && <KnowledgeInfo content={message.content} usage={message.usage}
            receipts={knowledgeReceipts(message)} errors={message.toolCalls.flatMap(call =>
              call.name === "knowledge_search" && call.status === "failed" && !call.knowledge?.warnings.length
                ? [call.output || "知识库检索失败"] : [])} />}
          {showDiff && (
            <Collapsible.Trigger asChild>
              <MessageAction tooltip="代码差异" className="ai-chat-message__diff-action">
                <FileDiff aria-hidden="true" size={14} />
              </MessageAction>
            </Collapsible.Trigger>
          )}
        </MessageActions>
        {(showActions || finishedAssistant) && (
          <div className="ai-chat-message__meta" data-interrupted={failed || cancelled}>
            {finishedAssistant && <WebSearchCitationLinks message={message} onOpen={onOpenSources} />}
            {timeLabel && <time dateTime={timestamp} title={timeDescription} aria-label={timeDescription}>{timeLabel}</time>}
          </div>
        )}
      </MessageToolbar>
      {showDiff && (
        <Collapsible.Content className="ai-chat-message__diff-panel">
          <AgentDiffContent conversationId={message.conversationId} messageId={message.id} callId={fileChange.callId} />
        </Collapsible.Content>
      )}
    </div>
  );
  return showDiff ? <Collapsible.Root asChild>{controls}</Collapsible.Root> : controls;
}
