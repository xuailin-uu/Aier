import { ListX } from "lucide-react";
import { attachmentVideoType } from "../../lib/attachment-video-type";
import { fileBase64 } from "./prepare-chat-files";
import { showAiTextGenerationFailureToast, showStartFailure } from "./generation-failure-toast";
import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import { composerDropHandlers, type DroppedFiles } from "../../lib/chat-drag";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { ImageScanningStatus } from "./AgentActivityIcon";
import { ReplyContextMenu, type ReplyContextActions } from "./ReplyContextMenu";
import { UserMessageContent } from "./UserMessageContent";
import { appendReasoning, reasoningBoundary, restoreReasoning, snapshotReasoning, type ReasoningStream } from "./reasoning-stream";
import { decodedFile } from "./chat-drop-files";
import { useChatFileSelection, useChatOwner, type SideSessions } from "./chat-view";
import { ChatStreamSequence } from "./chat-stream-sequence";
import { isGptModel, ReasoningText } from "./AgentThinking";
import { appendReplySelection } from "./message-context-actions";
import type { ChatDraftRequest } from "./companion-panel-model";
import { Channel } from "@tauri-apps/api/core";
import {
  Bot,
  Code2,
  Globe2,
  LoaderCircle,
  SendHorizontal,
  Square,
} from "lucide-react";
import {
  type ChangeEvent,
  type ClipboardEvent,
  type FormEvent,
  type KeyboardEvent,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import {
  Attachment,
  AttachmentInfo,
  AttachmentPreview,
  AttachmentRemove,
  Attachments,
  Message,
  MessageContent,
  MessageActions,
  MessageToolbar,
  MessageResponse,
  Shimmer,
  type AttachmentData,
} from "../../components/ai-elements";
import {
  commands,
  type AiChatRole,
  type AiChatUsage,
  type AiModel,
  type AiTransientChatMessage,
  type AiTransientChatStreamEvent,
  type AiTransientChatTask,
  type AiSideAttachment,
  type KnowledgeSelection,
  type KnowledgeReceipt,
} from "../../lib/ipc/bindings";
import { AgentModelSelector } from "../ai-settings/chat";
import { commandData, errorMessage } from "../local-terminal/ipc";
import {
  attachmentMediaKind,
  attachmentUsage, chatAttachmentAccept, inputFile,
  inferAttachmentMediaType,
  pastedAttachmentFiles,
} from "./attachment-media-type";
import { ChatAttachmentMenu, KnowledgeSelectionBar } from "./ChatKnowledgeMenu";
import { knowledgeRenderer, type OpenKnowledge } from "./KnowledgeEvidence";
import { KnowledgeInfo } from "./KnowledgeInfo";
import { ComposerParameterControls } from "./ComposerParameterControls";
import { isSendKey, useComposerPreferences } from "./composer-preferences";
import { ContextUsagePopup } from "./ContextUsagePopup";
import {
  activeExtraBodyControls,
  buildExtraBodySelections,
  effectiveExtraBodySelectedItemIds,
  type ExtraBodySelectionState,
} from "./extra-body-controls";
import {
  chatContextLimit,
  chatUsageTokens,
} from "./model-options";

const maxTransientMessages = 100;

type LocalAttachment = {
  id: string;
  fileName: string;
  mediaType: string;
  byteSize: number;
  dataBase64: string;
  previewUrl: string | null;
};

type DraftAttachment = LocalAttachment & {
  uploading: boolean;
};

type TransientMessage = {
  knowledge?: KnowledgeReceipt | null;
  thought?: ReasoningStream | undefined;
  gpt?: boolean;
  id: string;
  role: AiChatRole;
  content: string;
  status: "streaming" | "completed" | "cancelled" | "failed";
  attachments: LocalAttachment[];
  usage: AiChatUsage;
};

function emptyUsage(): AiChatUsage {
  return { inputTokens: null, outputTokens: null, contextLimit: null, trimmedTurns: 0 };
}

function toolLabel(tool: AiModel["config"]["builtInTools"][number]): string {
  return {
    webSearch: "联网搜索",
    webExtractor: "网页提取",
    codeInterpreter: "代码解释器",
  }[tool];
}

function requestMessage(message: TransientMessage): AiTransientChatMessage {
  return {
    role: message.role,
    content: message.content,
    attachments: message.attachments.map((attachment) => ({
      fileName: attachment.fileName,
      mediaType: attachment.mediaType,
      dataBase64: attachment.dataBase64,
    })),
  };
}

function AttachmentCard({
  attachment,
  onRemove,
}: {
  attachment: LocalAttachment;
  onRemove?: () => void;
}) {
  const data: AttachmentData = {
    id: attachment.id,
    type: "file",
    filename: attachment.fileName,
    byteSize: attachment.byteSize,
    ...(attachment.dataBase64 && attachmentVideoType(attachment.fileName)
      ? { readVideo: async () => attachment.dataBase64 } : {}),
    mediaType: attachment.mediaType,
    url: attachment.previewUrl ?? "",
    ...(attachment.previewUrl ? { previewUrl: attachment.previewUrl } : {}),
  };
  return (
    <Attachment data={data} {...(onRemove ? { onRemove } : {})}>
      <AttachmentPreview />
      <AttachmentInfo />
      {onRemove && <AttachmentRemove label={`移除 ${attachment.fileName}`} />}
    </Attachment>
  );
}

export function AiTransientSideChat({
  models,
  sessionId,
  sideSessions,
  active,
  draftRequest,
  onOpenKnowledge,
  ...replyContextActions
}: ReplyContextActions & {
  models: AiModel[];
  sessionId: string;
  sideSessions: SideSessions;
  active: boolean;
  draftRequest: ChatDraftRequest | undefined;
  onOpenKnowledge: OpenKnowledge;
}) {
  const initial = sideSessions.session(sessionId);
  const [messages, setMessages] = useState<TransientMessage[]>([]);
  const [input, setInput] = useState(initial?.input ?? "");
  const [knowledge, setKnowledge] = useState<KnowledgeSelection | undefined>(initial?.knowledge ?? undefined);
  const composerInputRef = useRef<HTMLTextAreaElement>(null);
  const appliedDraftRef = useRef<string | null>(null);
  useEffect(() => {
    if (!active || !draftRequest || appliedDraftRef.current === draftRequest.id) return;
    appliedDraftRef.current = draftRequest.id;
    try {
      setInput(appendReplySelection(input, draftRequest.text));
      composerInputRef.current?.focus();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }, [active, draftRequest, input]);
  const [attachments, setAttachments] = useState<DraftAttachment[]>([]);
  const [selectedModelId, setSelectedModelId] = useState<string | null>(initial?.selectedModelId ?? null);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [extraBodySelections, setExtraBodySelections] = useState<ExtraBodySelectionState>(initial?.extraBodySelections ?? {});
  const [sending, setSending] = useState(!!initial?.assistantMessageId);
  const [replayable, setReplayable] = useState(!!initial?.assistantMessageId);
  const [closing, setClosing] = useState(false);
  const [revision, setRevision] = useState(0);
  const [sequence] = useState(() => new ChatStreamSequence());
  const channelRef = useRef<Channel<AiTransientChatStreamEvent> | null>(null);
  const pendingStart = useRef<Promise<AiTransientChatTask> | null>(null);
  const retainedId = useRef(initial?.taskId ?? null);
  const viewportRef = useRef<HTMLDivElement>(null);
  const warnedOfIncompleteHistory = useRef(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const activeTaskIdRef = useRef(initial?.assistantMessageId ? initial.taskId : null);
  const assistantMessageIdRef = useRef(initial?.assistantMessageId ?? null);
  const mountedRef = useRef(true);
  const previewUrlsRef = useRef(new Set<string>());

  const chatModels = useMemo(
    () => models.filter((candidate) => candidate.purpose === "chat"),
    [models],
  );
  const model = chatModels.find((candidate) => candidate.id === selectedModelId)
    ?? chatModels.find((candidate) => candidate.isDefault)
    ?? chatModels[0]
    ?? null;
  const controls = useMemo(
    () => activeExtraBodyControls(model?.config.extraBodyParameters ?? [], extraBodySelections),
    [extraBodySelections, model?.config.extraBodyParameters],
  );
  const providers = useQuery({ queryKey: ["ai", "providers"], enabled: active, queryFn: () => commandData(commands.listAiProviders()) });
  const format = providers.data?.find(provider => provider.id === model?.providerId)?.apiFormat;
  const sessionFiles = [...messages.flatMap(message => message.attachments), ...attachments];
  const usage = attachmentUsage(sessionFiles, false, format, model?.config.capabilities.supportsVision);
  const [preparing, setPreparing] = useState(false);
  const isUploading = preparing || attachments.some((attachment) => attachment.uploading);
  const selectFiles = useChatFileSelection();
  useChatOwner(isUploading || closing || (sending && !replayable));
  const usageMessage = [...messages].reverse().find(
    (message) => message.role === "assistant" && chatUsageTokens(message.usage) !== null,
  );
  const used = usageMessage ? chatUsageTokens(usageMessage.usage) : null;
  const contextLimit = chatContextLimit(model, usageMessage?.usage.contextLimit);
  const latestMessageKey = messages.at(-1)?.content ?? "";

  useEffect(() => {
    const viewport = viewportRef.current;
    if (active && viewport) viewport.scrollTop = viewport.scrollHeight;
  }, [active, latestMessageKey, sending]);

  useLayoutEffect(() => {
    if (!initial) return;
    const restoreFile = (file: AiSideAttachment): LocalAttachment => {
      if (!file.mediaType.startsWith("image/")) return { ...file, previewUrl: null };
      const previewUrl = URL.createObjectURL(decodedFile(file.fileName, file.dataBase64, file.mediaType));
      previewUrlsRef.current.add(previewUrl);
      return { ...file, previewUrl };
    };
    setMessages(initial.messages.map(message => ({
      ...message, attachments: message.attachments.map(restoreFile),
      thought: message.thought ? restoreReasoning(message.thought, message.gpt) : undefined,
    })));
    setAttachments(initial.attachments.map(file => ({ ...restoreFile(file), uploading: false })));
  }, [initial]);

  useEffect(() => {
    if (!active || !initial || warnedOfIncompleteHistory.current) return;
    if (initial.messages.some(message => !message.gpt && message.id !== initial.assistantMessageId && message.thought?.incomplete)) {
      warnedOfIncompleteHistory.current = true;
      toast.warning("重接缓存容量不足，部分历史思考过程不完整");
    }
  }, [active, initial]);

  useLayoutEffect(() => sideSessions.attach(sessionId, {
    snapshot: () => {
      if (isUploading || closing || (sending && (!replayable || !activeTaskIdRef.current))) return null;
      const saveFile = ({ id, fileName, mediaType, byteSize, dataBase64 }: LocalAttachment) =>
        ({ id, fileName, mediaType, byteSize, dataBase64 });
      return {
        input, selectedModelId, extraBodySelections,
        ...(knowledge && { knowledge }),
        taskId: retainedId.current, assistantMessageId: assistantMessageIdRef.current,
        attachments: attachments.map(saveFile),
        messages: messages.map(message => ({
          ...message, attachments: message.attachments.map(saveFile),
          gpt: !!message.gpt, thought: snapshotReasoning(message.thought),
        })),
      };
    },
    close: async () => {
      setClosing(true);
      try {
        const starting = pendingStart.current;
        const pending = starting && await starting.catch(() => null);
        const taskId = pending?.taskId ?? retainedId.current;
        if (taskId) await commandData(commands.closeAiTransientChat({ sessionId, taskId }));
      } finally { if (mountedRef.current) setClosing(false); }
    },
  }));

  const detach = () => {
    const channel = channelRef.current;
    if (!channel) return;
    channelRef.current = null;
    channel.onmessage = () => undefined;
    const taskId = activeTaskIdRef.current;
    if (taskId) {
      void commandData(commands.detachAiTransientChat({ sessionId, taskId, channelId: channel.id }))
        .catch(() => undefined);
    }
  };

  useEffect(() => {
    mountedRef.current = true;
    const previewUrls = previewUrlsRef.current;
    return () => {
      mountedRef.current = false;
      detach();
      for (const url of previewUrls) URL.revokeObjectURL(url);
      previewUrls.clear();
    };
  }, [sessionId]);

  const updateAssistant = (
    updater: (message: TransientMessage) => TransientMessage,
  ) => {
    const assistantId = assistantMessageIdRef.current;
    if (!assistantId) return;
    setMessages((current) => current.map((message) => (
      message.id === assistantId ? updater(message) : message
    )));
  };

  const handleStreamEvent = (event: AiTransientChatStreamEvent) => {
    if (!mountedRef.current || event.sessionId !== sessionId) return;
    const { payload } = event;
    if (activeTaskIdRef.current && event.taskId !== activeTaskIdRef.current) return;
    const action = sequence.accept(event.taskId, event.sequence, payload.type === "started");
    if (action === "resubscribe") {
      detach();
      setRevision(value => value + 1);
    }
    if (action !== "deliver") return;
    if (payload.type === "started") {
      retainedId.current = activeTaskIdRef.current = payload.task.taskId;
      setReplayable(payload.task.replayable);
      return;
    }
    if (payload.type === "knowledge") {
      updateAssistant(message => ({ ...message, knowledge: payload.receipt }));
      return;
    }
    if (payload.type === "reasoningSnapshot") {
      if (payload.thought.incomplete) toast.warning("本轮思考过程超过重接缓存容量，保留的过程不完整");
      updateAssistant(message => ({ ...message, thought: restoreReasoning(payload.thought, !!message.gpt, message.thought) }));
      return;
    }
    if (payload.type === "reasoningDelta") {
      updateAssistant(message => ({ ...message, thought: appendReasoning(message.thought, payload.delta, !!message.gpt) }));
      return;
    }
    if (payload.type === "textDelta") {
      updateAssistant((message) => ({
        ...message,
        thought: reasoningBoundary(message.thought),
        content: payload.snapshot ? payload.delta : message.content + payload.delta,
      }));
      return;
    }
    if (payload.type === "contextTrimmed") {
      toast.info(`为适配上下文窗口，已从本次请求裁剪较早的 ${payload.turns} 轮对话。`);
      return;
    }
    if (payload.type === "usage") {
      updateAssistant((message) => ({ ...message, usage: payload.usage }));
      return;
    }
    sequence.finish(event.taskId);
    channelRef.current = null;
    if (payload.type === "completed") {
      updateAssistant((message) => ({
        ...message,
        content: payload.content,
        status: "completed",
        usage: payload.usage,
      }));
      activeTaskIdRef.current = null;
      assistantMessageIdRef.current = null;
      setSending(false);
      return;
    }
    if (payload.type === "cancelled") {
      updateAssistant((message) => ({
        ...message,
        content: payload.content || message.content,
        status: "cancelled",
      }));
      activeTaskIdRef.current = null;
      assistantMessageIdRef.current = null;
      setSending(false);
      return;
    }
    if (payload.type === "failed") {
      updateAssistant((message) => ({ ...message, status: "failed" }));
      if (payload.code !== "ai.cancelled") showAiTextGenerationFailureToast(payload);
      activeTaskIdRef.current = null;
      assistantMessageIdRef.current = null;
      setSending(false);
    }
  };

  const onEvent = useEffectEvent(handleStreamEvent);
  useEffect(() => {
    if (!sending || !replayable) return;
    if (!active) {
      detach();
      return;
    }
    const taskId = activeTaskIdRef.current;
    if (!taskId || channelRef.current) return;
    const channel = new Channel<AiTransientChatStreamEvent>();
    channelRef.current = channel;
    channel.onmessage = event => { if (channelRef.current === channel) onEvent(event); };
    void commandData(commands.subscribeAiTransientChat({ sessionId, taskId }, channel)).then(() => {
      if (channelRef.current !== channel) {
        void commandData(commands.detachAiTransientChat({ sessionId, taskId, channelId: channel.id })).catch(() => undefined);
      }
    }).catch(reason => {
      if (channelRef.current !== channel) return;
      channelRef.current = null;
      toast.error(errorMessage(reason));
    });
  }, [active, sending, replayable, revision, sessionId]);

  const addFiles = async (source: DroppedFiles) => {
    if (sending || isUploading) return;
    const accepted = sessionFiles.map(({ fileName, mediaType, byteSize }) => ({ fileName, mediaType, byteSize }));
    setPreparing(true);
    try {
      const files = typeof source === "function" ? [await source()] : source;
      for (const file of files) {
        if (!mountedRef.current) return;
        const mediaType = inferAttachmentMediaType(file.name, file.type);
        const mediaKind = attachmentMediaKind(file.name, file.type);
        const { warning } = attachmentUsage([...accepted, inputFile(file)], false, format, model?.config.capabilities.supportsVision);
        if (warning) {
          toast.warning(warning);
          continue;
        }
        const id = crypto.randomUUID();
        const previewUrl = mediaKind === "image" ? URL.createObjectURL(file) : null;
        if (previewUrl) previewUrlsRef.current.add(previewUrl);
        const draft: DraftAttachment = {
          id,
          fileName: file.name,
          mediaType,
          byteSize: file.size,
          dataBase64: "",
          previewUrl,
          uploading: true,
        };
        setAttachments((current) => [...current, draft]);
        try {
          const dataBase64 = await fileBase64(file);
          accepted.push(inputFile(file));
          if (!mountedRef.current) return;
          setAttachments((current) => current.map((attachment) => (
            attachment.id === id ? { ...attachment, dataBase64, uploading: false } : attachment
          )));
        } catch (error) {
          if (previewUrl) {
            URL.revokeObjectURL(previewUrl);
            previewUrlsRef.current.delete(previewUrl);
          }
          setAttachments((current) => current.filter((attachment) => attachment.id !== id));
          toast.error(errorMessage(error));
        }
      }
    } catch (error) {
      if (mountedRef.current) toast.error(errorMessage(error));
    } finally {
      if (mountedRef.current) setPreparing(false);
    }
  };

  const changeAttachments = async (event: ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(event.target.files ?? []);
    event.target.value = "";
    await addFiles(files);
  };

  const pasteAttachments = async (event: ClipboardEvent<HTMLTextAreaElement>) => {
    if (sending || isUploading) return;
    const files = pastedAttachmentFiles(event.clipboardData);
    if (files.length === 0) return;
    event.preventDefault();
    await addFiles(files);
  };

  const removeAttachment = (attachment: DraftAttachment) => {
    if (attachment.previewUrl) {
      URL.revokeObjectURL(attachment.previewUrl);
      previewUrlsRef.current.delete(attachment.previewUrl);
    }
    setAttachments((current) => current.filter((item) => item.id !== attachment.id));
  };

  const send = async (event: FormEvent) => {
    event.preventDefault();
    const content = input.trim();
    if (sending || isUploading || (!content && attachments.length === 0)) return;
    if (!model) {
      toast.warning("请先在模型池中配置一个对话模型。");
      return;
    }
    if (usage.warning) {
      toast.warning(usage.warning);
      return;
    }
    if (attachments.some(file => file.mediaType === "application/x-toolbox-binary")) {
      toast.warning("此二进制文件需要 Agent 工具读取，请拖入主对话或移除附件。");
      return;
    }
    if (knowledge && !content) {
      toast.warning("请先输入需要检索的问题。");
      return;
    }
    const userMessage: TransientMessage = {
      id: crypto.randomUUID(),
      role: "user",
      content,
      status: "completed",
      attachments: attachments.map(({ uploading: _uploading, ...attachment }) => attachment),
      usage: emptyUsage(),
    };
    const assistantMessage: TransientMessage = {
      id: crypto.randomUUID(),
      role: "assistant",
      gpt: isGptModel(model?.modelId),
      content: "",
      status: "streaming",
      attachments: [],
      usage: emptyUsage(),
    };
    const reusableHistory = messages.filter(
      (message) => message.role === "user" || message.status === "completed",
    );
    const boundedHistory = [...reusableHistory, userMessage]
      .slice(-(maxTransientMessages - 1));
    while (boundedHistory[0]?.role === "assistant") boundedHistory.shift();
    const requestHistory = boundedHistory.map(requestMessage);
    assistantMessageIdRef.current = assistantMessage.id;
    setMessages((current) => {
      const next = [...current, userMessage, assistantMessage].slice(-maxTransientMessages);
      const retained = new Set(next.map((message) => message.id));
      for (const removed of current.filter((message) => !retained.has(message.id))) {
        for (const attachment of removed.attachments) {
          if (!attachment.previewUrl) continue;
          URL.revokeObjectURL(attachment.previewUrl);
          previewUrlsRef.current.delete(attachment.previewUrl);
        }
      }
      return next;
    });
    setInput("");
    setAttachments([]);
    setSending(true);
    setReplayable(false);
    const channel = new Channel<AiTransientChatStreamEvent>();
    channelRef.current = channel;
    channel.onmessage = event => { if (channelRef.current === channel) handleStreamEvent(event); };
    try {
      pendingStart.current = commandData(commands.startAiTransientChat({
        sessionId,
        modelConfigId: model.id,
        messages: requestHistory,
        ...(knowledge && { knowledge }),
        extraBodySelections: buildExtraBodySelections(controls, extraBodySelections),
      }, channel));
      const task = await pendingStart.current;
      if (mountedRef.current && assistantMessageIdRef.current === assistantMessage.id) {
        retainedId.current = activeTaskIdRef.current = task.taskId;
        setReplayable(task.replayable);
      }
    } catch (error) {
      if (!mountedRef.current) return;
      updateAssistant((message) => ({ ...message, status: "failed" }));
      showStartFailure(error);
      activeTaskIdRef.current = null;
      assistantMessageIdRef.current = null;
      setSending(false);
    } finally {
      pendingStart.current = null;
    }
  };

  const stop = async () => {
    try {
      await commandData(commands.cancelAiTransientChat({ sessionId }));
    } catch (error) {
      if (mountedRef.current) toast.error(errorMessage(error));
    }
  };

  const composerPreferences = useComposerPreferences(messages,
    active && !!model && !sending && !input && !attachments.length, setInput, model?.id, null);

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || composerPreferences.handleSuggestion(event)) return;
    if (isSendKey(event, composerPreferences.sendKey) && !sending) {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
    }
  };

  if (!active) return null;
  return (
    <section className="ai-chat-side-chat" aria-label="临时侧边聊天" data-reply-menu-boundary>
      <div className="ai-chat-side-chat__messages" data-reply-preview-boundary ref={viewportRef} aria-live="polite">
        {messages.length === 0 ? (
          <div className="empty-panel empty-panel--fill">
            <Bot size={28} aria-hidden="true" />
            <strong>开始临时对话</strong>
            <span>此标签默认为空，关闭后不会保存聊天内容。</span>
          </div>
        ) : messages.map((message, index) => (
          <Message from={message.role} key={message.id}
            knowledgeCitation={message.knowledge ? knowledgeRenderer([message.knowledge], onOpenKnowledge) : undefined}>
            {message.attachments.length > 0 && (
              <Attachments variant="grid">
                {message.attachments.map((attachment) => (
                  <AttachmentCard attachment={attachment} key={attachment.id} />
                ))}
              </Attachments>
            )}
            <ReplyContextMenu {...replyContextActions} enabled={message.role === "assistant"}>
              <MessageContent>
                {message.thought?.raw.trim() && (!message.gpt || message.status === "streaming") && (
                  !message.gpt && message.thought.segments?.length
                    ? message.thought.segments.map(seg => (
                      <ReasoningText
                        key={seg.id}
                        text={seg.raw}
                        draft={false}
                      />
                    ))
                    : (
                      <ReasoningText text={message.thought.raw} draft={!!message.gpt} />
                    )
                )}
                {message.role === "user" && message.content ? (
                  <UserMessageContent content={message.content} />
                ) : message.content ? (
                  <MessageResponse isAnimating={message.status === "streaming"}>
                    {message.content}
                  </MessageResponse>
                ) : message.status === "streaming" ? (
                  message.thought?.raw.trim() ? null :
                  messages[index - 1]?.attachments.some(file => file.mediaType.startsWith("image/")) ? <ImageScanningStatus /> :
                  <Shimmer as="span" className="ai-chat-thinking">正在思考…</Shimmer>
                ) : null}
                {message.status === "failed" && (
                  <small className="ai-chat-message__status">本轮回复已中断</small>
                )}
                {message.status === "cancelled" && (
                  <small className="ai-chat-message__status ai-chat-message__status--cancelled">
                    本次回复已终止
                  </small>
                )}
              </MessageContent>
            </ReplyContextMenu>
            {message.knowledge && message.status !== "streaming" && (
              <MessageToolbar><MessageActions>
                <KnowledgeInfo content={message.content} usage={message.usage} receipts={[message.knowledge]} />
              </MessageActions></MessageToolbar>
            )}
          </Message>
        ))}
      </div>

      <form
        className="ai-chat-composer"
        onSubmit={send}
        {...composerDropHandlers(addFiles, text => {
          try {
            setInput(appendReplySelection(input, text));
            composerInputRef.current?.focus();
          } catch (error) { toast.warning(errorMessage(error)); }
        }, !sending && !isUploading)}
      >
        {knowledge && <KnowledgeSelectionBar selection={knowledge} onChange={setKnowledge} />}
        {attachments.length > 0 && (
          <div className="ai-chat-composer__attachments">
            <Attachments variant="grid">
              {attachments.length > 3 && (
                <button type="button" className="ai-chat-clear-attachments" aria-label="清空附件" title="清空附件"
                  disabled={isUploading} onClick={() => attachments.forEach(removeAttachment)}>
                  <ListX size={17} />
                </button>
              )}
              {attachments.map((attachment) => (
                <Attachment
                  data={{
                    id: attachment.id,
                    type: "file",
                    filename: attachment.fileName,
                    byteSize: attachment.byteSize,
                    ...(attachment.dataBase64 && attachmentVideoType(attachment.fileName)
                      ? { readVideo: async () => attachment.dataBase64 } : {}),
                    mediaType: attachment.mediaType,
                    url: attachment.previewUrl ?? "",
                    ...(attachment.previewUrl ? { previewUrl: attachment.previewUrl } : {}),
                  }}
                  key={attachment.id}
                  {...(attachment.uploading ? {} : { onRemove: () => removeAttachment(attachment) })}
                >
                  <AttachmentPreview />
                  <AttachmentInfo />
                  {attachment.uploading ? (
                    <LoaderCircle className="ai-element-attachment__loading is-spinning" size={13} />
                  ) : (
                    <AttachmentRemove label={`移除 ${attachment.fileName}`} />
                  )}
                </Attachment>
              ))}
            </Attachments>
            <span className="ai-chat-attachment-size">
              {usage.label}
            </span>
          </div>
        )}
        <div className="ai-chat-composer__input">
          <textarea
            ref={composerInputRef}
            value={stripUserSkillPrefix(input)}
            onChange={(event) => setInput(event.target.value)}
            onPaste={(event) => void pasteAttachments(event)}
            placeholder={composerPreferences.placeholder ?? (model ? "输入消息，或输入 / 使用命令…" : "请先配置对话模型")}
            onKeyDown={handleKeyDown}
          />
        </div>
        <footer>
          <div className="ai-chat-composer__tools">
            <ChatAttachmentMenu selection={knowledge} onChange={setKnowledge} onAttach={() => selectFiles(fileInputRef.current)}
              preparing={preparing} disabled={sending || isUploading} />
            <input
              ref={fileInputRef}
              type="file"
              multiple
              hidden
              accept={chatAttachmentAccept(format)}
              onChange={(event) => void changeAttachments(event)}
            />
            <div className="ai-chat-model">
              <AgentModelSelector
                composer
                title="对话模型"
                models={chatModels}
                value={model?.id ?? null}
                allowInherit={false}
                disabled={sending}
                open={modelMenuOpen}
                onOpenChange={setModelMenuOpen}
                onSelect={id => {
                  if (!id) return;
                  setSelectedModelId(id);
                  setExtraBodySelections({});
                  setModelMenuOpen(false);
                }}
              />
            </div>
            <ComposerParameterControls
              controls={controls}
              selectedItemIds={(control) => effectiveExtraBodySelectedItemIds(
                control,
                extraBodySelections[control.controlId],
              )}
              onChange={(controlId, selectedItemIds) => setExtraBodySelections((current) => ({
                ...current,
                [controlId]: selectedItemIds,
              }))}
            />
            {model?.config.builtInTools.map((tool) => (
              <span className="ai-chat-tool" key={tool} title={toolLabel(tool)} aria-label={toolLabel(tool)}>
                {tool === "webSearch" ? <Globe2 size={13} /> : <Code2 size={13} />}
                {toolLabel(tool)}
              </span>
            ))}
          </div>
          <div className="ai-chat-composer__actions">
            {composerPreferences.showContext && <ContextUsagePopup
              maxTokens={contextLimit}
              usage={usageMessage?.usage}
              usedTokens={used}
            />}
            {sending ? (
              <button
                className="ai-chat-send"
                type="button"
                onClick={() => void stop()}
                aria-label="停止生成"
              >
                <Square size={14} />
              </button>
            ) : (
              <button
                className="ai-chat-send"
                type="submit"
                aria-label="发送侧边消息"
                disabled={
                  !model
                  || (!input.trim() && attachments.length === 0)
                  || isUploading
                }
              >
                <SendHorizontal size={16} />
              </button>
            )}
          </div>
        </footer>
      </form>
    </section>
  );
}
