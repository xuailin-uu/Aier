import { Check, Copy, FileDiff, GitBranch, RotateCcw } from "lucide-react";
import { Collapsible } from "radix-ui";

import { MessageAction, MessageActions, MessageToolbar } from "../../components/ai-elements";
import type { AiChatMessage } from "../../lib/ipc/bindings";
import { AgentFileDiff } from "./AgentFileDiff";
import { latestAgentFileChange } from "./agent-execution-model";
import { messageFailureReason } from "./generation-failure-toast";
import { formatMessageDateTime } from "./message-time";

type Props = {
  message: AiChatMessage;
  latest: boolean;
  busy: boolean;
  copied: boolean;
  retranslating: boolean;
  branching: boolean;
  onBranch: () => void;
  onCopy: (text: string) => void;
  onRegenerate: () => void;
};

export function ChatMessageToolbar({ message, latest, busy, copied, retranslating, branching, onBranch, onCopy, onRegenerate }: Props) {
  const interrupted = message.role === "assistant" && message.generationKind === "chat"
    && (message.status === "failed" || message.status === "cancelled");
  const hasResult = !!message.content || message.attachments.length > 0;
  const showActions = !message.contextCompression && (interrupted || (message.status === "completed" && hasResult));
  const finishedAssistant = message.role === "assistant" && message.status !== "streaming";
  const fileChange = finishedAssistant ? latestAgentFileChange(message.toolCalls) : null;
  const showDiff = fileChange && fileChange.summary.files > 0;
  if (!showActions && !finishedAssistant) return null;

  const text = message.content || (message.status === "failed"
    ? messageFailureReason(message.agentFailureCode, message.agentFailureMessage) : "");
  const image = message.generationKind === "imageGeneration";
  const translation = message.generationKind === "translation";
  const regenerate = translation ? "重新翻译" : image ? "重新生图" : "重新生成";
  return (
    <Collapsible.Root className="ai-chat-message-controls">
      {showDiff && <Collapsible.Content>
        <AgentFileDiff conversationId={message.conversationId} messageId={message.id} callId={fileChange.callId} />
      </Collapsible.Content>}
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
          {showDiff && <Collapsible.Trigger asChild>
            <MessageAction tooltip="代码差异" className="ai-chat-message__diff-action">
              <FileDiff aria-hidden="true" size={14} />
            </MessageAction>
          </Collapsible.Trigger>}
        </MessageActions>
        {showActions && !interrupted && (
          <div className="ai-chat-message__meta">
            <time dateTime={message.updatedAt}>{formatMessageDateTime(message.updatedAt)}</time>
          </div>
        )}
      </MessageToolbar>
    </Collapsible.Root>
  );
}
