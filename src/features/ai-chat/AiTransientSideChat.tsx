import { Channel } from "@tauri-apps/api/core";
import {
  Bot,
  Braces,
  Check,
  ChevronDown,
  Code2,
  Globe2,
  LoaderCircle,
  MessageSquareText,
  Paperclip,
  ScanEye,
  SendHorizontal,
  Sparkles,
  Square,
  SquareFunction,
} from "lucide-react";
import {
  type ChangeEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Link } from "react-router-dom";

import {
  Attachment,
  AttachmentInfo,
  AttachmentPreview,
  AttachmentRemove,
  Attachments,
  Context,
  ContextContent,
  ContextContentBody,
  ContextContentHeader,
  ContextInputUsage,
  ContextOutputUsage,
  ContextTrigger,
  Message,
  MessageContent,
  MessageResponse,
  ModelSelector,
  ModelSelectorCapability,
  ModelSelectorContent,
  ModelSelectorEmpty,
  ModelSelectorGroup,
  ModelSelectorInput,
  ModelSelectorItem,
  ModelSelectorList,
  ModelSelectorName,
  ModelSelectorTrigger,
  Shimmer,
  type AttachmentData,
} from "../../components/ai-elements";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "../../components/ui";
import {
  commands,
  type AiChatRole,
  type AiChatUsage,
  type AiModel,
  type AiTransientChatMessage,
  type AiTransientChatStreamEvent,
} from "../../lib/ipc/bindings";
import { AiEntityIcon } from "../ai-settings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { inferAttachmentMediaType } from "./attachment-media-type";
import {
  activeExtraBodyControls,
  buildExtraBodySelections,
  effectiveExtraBodySelectedItemIds,
  extraBodyControlSummary,
  type ExtraBodyControl,
  type ExtraBodySelectionState,
} from "./extra-body-controls";
import {
  groupModelsByProvider,
  modelCapabilityKinds,
  type ModelCapabilityKind,
} from "./model-options";

const maxAttachments = 8;
const maxAttachmentBytes = 5 * 1024 * 1024;
const maxSessionAttachmentBytes = 40 * 1024 * 1024;
const maxTransientMessages = 100;
const acceptedImages = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
const acceptedText = new Set([
  "text/plain",
  "text/markdown",
  "text/javascript",
  "text/css",
  "application/json",
  "application/typescript",
  "application/javascript",
  "application/yaml",
]);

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

function usedTokens(usage: AiChatUsage): number | null {
  if (usage.inputTokens === null && usage.outputTokens === null) return null;
  return (usage.inputTokens ?? 0) + (usage.outputTokens ?? 0);
}

function isTextFile(file: File): boolean {
  return acceptedText.has(file.type)
    || /\.(txt|md|json|ts|tsx|js|jsx|css|rs|py|java|go|yaml|yml)$/i.test(file.name);
}

async function fileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    let settled = false;
    const finish = (callback: () => void) => {
      if (settled) return;
      settled = true;
      clearTimeout(timeout);
      callback();
    };
    const timeout = window.setTimeout(() => {
      finish(() => {
        reader.abort();
        reject(new Error("读取附件超时，请重试"));
      });
    }, 30_000);
    reader.onerror = () => finish(() => reject(new Error("无法读取附件")));
    reader.onabort = () => finish(() => reject(new Error("附件读取已取消")));
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const separator = result.indexOf(",");
      if (separator < 0) finish(() => reject(new Error("附件编码失败")));
      else finish(() => resolve(result.slice(separator + 1)));
    };
    try {
      reader.readAsDataURL(file);
    } catch (error) {
      finish(() => reject(error instanceof Error ? error : new Error("无法读取附件")));
    }
  });
}

function toolLabel(tool: AiModel["config"]["builtInTools"][number]): string {
  return {
    webSearch: "联网搜索",
    webExtractor: "网页提取",
    codeInterpreter: "代码解释器",
  }[tool];
}

function ModelCapabilityIcon({ kind }: { kind: ModelCapabilityKind }) {
  const values = {
    vision: { label: "支持图片理解", icon: <ScanEye aria-hidden="true" size={16} /> },
    functionCalling: { label: "支持 Function Calling", icon: <SquareFunction aria-hidden="true" size={16} /> },
    structuredOutput: { label: "支持结构化输出", icon: <Braces aria-hidden="true" size={16} /> },
    text: { label: "文本对话模型", icon: <MessageSquareText aria-hidden="true" size={16} /> },
  } satisfies Record<ModelCapabilityKind, { label: string; icon: ReactNode }>;
  const value = values[kind];
  return (
    <ModelSelectorCapability aria-label={value.label} title={value.label}>
      {value.icon}
    </ModelSelectorCapability>
  );
}

function ExtraBodyControlMenu({
  control,
  selectedItemIds,
  onChange,
}: {
  control: ExtraBodyControl;
  selectedItemIds: string[];
  onChange: (selectedItemIds: string[]) => void;
}) {
  const selected = new Set(selectedItemIds);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button className="ai-chat-extra-body-control" type="button" title={control.label}>
          <span>{control.label}</span>
          <small>{extraBodyControlSummary(control, selectedItemIds)}</small>
          <ChevronDown size={13} aria-hidden="true" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent className="ai-chat-extra-body-menu" align="start" sideOffset={6} collisionPadding={8}>
        <DropdownMenuLabel className="ai-chat-extra-body-menu__label">{control.label}</DropdownMenuLabel>
        {control.mode === "single" ? (
          <DropdownMenuRadioGroup value={selectedItemIds[0] ?? ""} onValueChange={(itemId) => onChange([itemId])}>
            {control.options.map((option) => (
              <DropdownMenuRadioItem className="ai-chat-extra-body-menu__item" key={option.id} value={option.id}>
                <span><strong>{option.label}</strong></span>
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        ) : control.options.map((option) => (
          <DropdownMenuCheckboxItem
            checked={selected.has(option.id)}
            className="ai-chat-extra-body-menu__item"
            key={option.id}
            onCheckedChange={(checked) => onChange(checked
              ? [...selectedItemIds, option.id]
              : selectedItemIds.filter((itemId) => itemId !== option.id))}
            onSelect={(event) => event.preventDefault()}
          >
            <span><strong>{option.label}</strong></span>
          </DropdownMenuCheckboxItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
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
}: {
  models: AiModel[];
  sessionId: string;
}) {
  const [messages, setMessages] = useState<TransientMessage[]>([]);
  const [input, setInput] = useState("");
  const [attachments, setAttachments] = useState<DraftAttachment[]>([]);
  const [selectedModelId, setSelectedModelId] = useState<string | null>(null);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [extraBodySelections, setExtraBodySelections] = useState<ExtraBodySelectionState>({});
  const [sending, setSending] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const viewportRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const activeTaskIdRef = useRef<string | null>(null);
  const assistantMessageIdRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const previewUrlsRef = useRef(new Set<string>());

  const chatModels = useMemo(
    () => models.filter((candidate) => candidate.purpose === "chat"),
    [models],
  );
  const groupedModels = useMemo(() => groupModelsByProvider(chatModels), [chatModels]);
  const model = chatModels.find((candidate) => candidate.id === selectedModelId)
    ?? chatModels.find((candidate) => candidate.isDefault)
    ?? chatModels[0]
    ?? null;
  const controls = useMemo(
    () => activeExtraBodyControls(model?.config.extraBodyParameters ?? [], extraBodySelections),
    [extraBodySelections, model?.config.extraBodyParameters],
  );
  const historicalAttachmentBytes = messages.reduce(
    (total, message) => total + message.attachments.reduce(
      (messageTotal, attachment) => messageTotal + attachment.byteSize,
      0,
    ),
    0,
  );
  const draftAttachmentBytes = attachments.reduce(
    (total, attachment) => total + attachment.byteSize,
    0,
  );
  const isUploading = attachments.some((attachment) => attachment.uploading);
  const hasUnsupportedImage = attachments.some((attachment) => acceptedImages.has(attachment.mediaType))
    && !model?.config.capabilities.supportsVision;
  const usageMessage = [...messages].reverse().find(
    (message) => message.role === "assistant" && usedTokens(message.usage) !== null,
  );
  const used = usageMessage ? usedTokens(usageMessage.usage) ?? 0 : 0;
  const contextLimit = model?.config.contextWindow ?? usageMessage?.usage.contextLimit ?? null;
  const latestMessageKey = messages.at(-1)?.content ?? "";

  useEffect(() => {
    const viewport = viewportRef.current;
    if (viewport) viewport.scrollTop = viewport.scrollHeight;
  }, [latestMessageKey, sending]);

  useEffect(() => {
    mountedRef.current = true;
    const previewUrls = previewUrlsRef.current;
    return () => {
      mountedRef.current = false;
      void commandData(commands.cancelAiTransientChat({ sessionId })).catch(() => undefined);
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
    if (payload.type === "started") {
      activeTaskIdRef.current = payload.task.taskId;
      return;
    }
    if (activeTaskIdRef.current && event.taskId !== activeTaskIdRef.current) return;
    activeTaskIdRef.current = event.taskId;
    if (payload.type === "textDelta") {
      updateAssistant((message) => ({
        ...message,
        content: payload.snapshot ? payload.delta : message.content + payload.delta,
      }));
      return;
    }
    if (payload.type === "contextTrimmed") {
      setNotice(`为适配上下文窗口，已从本次请求裁剪较早的 ${payload.turns} 轮对话。`);
      return;
    }
    if (payload.type === "usage") {
      updateAssistant((message) => ({ ...message, usage: payload.usage }));
      return;
    }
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
      setNotice(payload.message);
      activeTaskIdRef.current = null;
      assistantMessageIdRef.current = null;
      setSending(false);
    }
  };

  const addFiles = async (files: File[]) => {
    if (sending || isUploading) return;
    let nextCount = attachments.length;
    let nextBytes = historicalAttachmentBytes + draftAttachmentBytes;
    for (const file of files) {
      const mediaType = inferAttachmentMediaType(file.name, file.type);
      if ((!acceptedImages.has(mediaType) && !isTextFile(file)) || file.size > maxAttachmentBytes) {
        setNotice(`“${file.name}”不是支持的图片/文本文件，或超过 5MB。`);
        continue;
      }
      if (nextCount >= maxAttachments || nextBytes + file.size > maxSessionAttachmentBytes) {
        setNotice("单条消息最多 8 个附件，当前临时标签的历史附件总计不能超过 40MB。");
        break;
      }
      nextCount += 1;
      nextBytes += file.size;
      const id = crypto.randomUUID();
      const previewUrl = acceptedImages.has(mediaType) ? URL.createObjectURL(file) : null;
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
        setNotice(errorMessage(error));
      }
    }
  };

  const changeAttachments = async (event: ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(event.target.files ?? []);
    event.target.value = "";
    await addFiles(files);
  };

  const dropAttachments = async (event: DragEvent<HTMLFormElement>) => {
    event.preventDefault();
    await addFiles(Array.from(event.dataTransfer.files));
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
      setNotice("请先在模型池中配置一个对话模型。");
      return;
    }
    if (hasUnsupportedImage) {
      setNotice("当前模型不支持图片，请更换多模态模型或移除图片附件。");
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
    setNotice(null);
    setSending(true);
    const channel = new Channel<AiTransientChatStreamEvent>();
    channel.onmessage = handleStreamEvent;
    try {
      const task = await commandData(commands.startAiTransientChat({
        sessionId,
        modelConfigId: model.id,
        messages: requestHistory,
        extraBodySelections: buildExtraBodySelections(controls, extraBodySelections),
      }, channel));
      if (mountedRef.current) activeTaskIdRef.current = task.taskId;
    } catch (error) {
      if (!mountedRef.current) return;
      updateAssistant((message) => ({ ...message, status: "failed" }));
      setNotice(errorMessage(error));
      activeTaskIdRef.current = null;
      assistantMessageIdRef.current = null;
      setSending(false);
    }
  };

  const stop = async () => {
    try {
      await commandData(commands.cancelAiTransientChat({ sessionId }));
    } catch (error) {
      if (mountedRef.current) setNotice(errorMessage(error));
    }
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && !event.shiftKey && !sending) {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
    }
  };

  return (
    <section className="ai-chat-side-chat" aria-label="临时侧边聊天">
      <div className="ai-chat-side-chat__messages" ref={viewportRef} aria-live="polite">
        {messages.length === 0 ? (
          <div className="ai-chat-side-chat__empty">
            <Bot size={28} aria-hidden="true" />
            <strong>开始临时对话</strong>
            <span>此标签默认为空，关闭后不会保存聊天内容。</span>
          </div>
        ) : messages.map((message) => (
          <Message from={message.role} key={message.id}>
            {message.attachments.length > 0 && (
              <Attachments variant="grid">
                {message.attachments.map((attachment) => (
                  <AttachmentCard attachment={attachment} key={attachment.id} />
                ))}
              </Attachments>
            )}
            <MessageContent>
              {message.content ? (
                <MessageResponse isAnimating={message.status === "streaming"}>
                  {message.content}
                </MessageResponse>
              ) : message.status === "streaming" ? (
                <Shimmer as="span" className="ai-chat-thinking">正在思考…</Shimmer>
              ) : null}
              {message.status === "failed" && (
                <small className="ai-chat-message__status">生成失败</small>
              )}
              {message.status === "cancelled" && (
                <small className="ai-chat-message__status ai-chat-message__status--cancelled">
                  本次回复已终止
                </small>
              )}
            </MessageContent>
          </Message>
        ))}
      </div>

      <form
        className="ai-chat-composer"
        onSubmit={send}
        onDragOver={(event) => event.preventDefault()}
        onDrop={(event) => void dropAttachments(event)}
      >
        {attachments.length > 0 && (
          <div className="ai-chat-composer__attachments">
            <Attachments variant="grid">
              {attachments.map((attachment) => (
                <Attachment
                  data={{
                    id: attachment.id,
                    type: "file",
                    filename: attachment.fileName,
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
                    <LoaderCircle className="ai-element-attachment__loading" size={13} />
                  ) : (
                    <AttachmentRemove label={`移除 ${attachment.fileName}`} />
                  )}
                </Attachment>
              ))}
            </Attachments>
            <span className="ai-chat-attachment-size">
              当前标签附件 {((historicalAttachmentBytes + draftAttachmentBytes) / 1024 / 1024).toFixed(1)} / 40 MB
            </span>
          </div>
        )}
        {notice && <p className="ai-chat-notice">{notice}</p>}
        <div className="ai-chat-composer__input">
          <textarea
            value={input}
            onChange={(event) => setInput(event.target.value)}
            placeholder={model ? "输入消息，或输入 / 使用命令…" : "请先配置对话模型"}
            onKeyDown={handleKeyDown}
          />
        </div>
        <footer>
          <div className="ai-chat-composer__tools">
            <button
              type="button"
              className="icon-button"
              onClick={() => fileInputRef.current?.click()}
              disabled={sending || isUploading || attachments.length >= maxAttachments}
              aria-label="添加附件"
            >
              <Paperclip size={16} />
            </button>
            <input
              ref={fileInputRef}
              type="file"
              multiple
              hidden
              accept="image/png,image/jpeg,image/webp,image/gif,text/plain,text/markdown,application/json"
              onChange={(event) => void changeAttachments(event)}
            />
            <div className="ai-chat-model">
              <ModelSelector open={modelMenuOpen} onOpenChange={setModelMenuOpen}>
                <ModelSelectorTrigger asChild>
                  <button type="button" disabled={sending}>
                    {model ? (
                      <AiEntityIcon
                        icon={model.icon ?? model.providerIcon}
                        kind="model"
                        size={15}
                      />
                    ) : (
                      <Sparkles size={15} />
                    )}
                    {model?.displayName ?? "选择模型"}
                    <ChevronDown size={14} />
                  </button>
                </ModelSelectorTrigger>
                <ModelSelectorContent title="选择对话模型">
                  <ModelSelectorInput placeholder="搜索供应商或模型…" />
                  <ModelSelectorList>
                    <ModelSelectorEmpty>
                      {chatModels.length === 0 ? (
                        <Link to="/settings/ai/models" onClick={() => setModelMenuOpen(false)}>
                          没有文本或多模态模型，前往模型池配置
                        </Link>
                      ) : "没有匹配模型"}
                    </ModelSelectorEmpty>
                    {groupedModels.map(([provider, candidates]) => (
                      <ModelSelectorGroup heading={provider} key={provider}>
                        {candidates.map((candidate) => (
                          <ModelSelectorItem
                            key={candidate.id}
                            keywords={[
                              candidate.providerName,
                              candidate.displayName,
                              candidate.modelId,
                            ]}
                            onSelect={() => {
                              setSelectedModelId(candidate.id);
                              setExtraBodySelections({});
                              setModelMenuOpen(false);
                            }}
                            value={candidate.id}
                          >
                            <AiEntityIcon
                              icon={candidate.icon ?? candidate.providerIcon}
                              kind="model"
                              size={18}
                            />
                            <ModelSelectorName>{candidate.displayName}</ModelSelectorName>
                            <span className="ai-element-model-selector__capabilities">
                              {modelCapabilityKinds(candidate.config.capabilities).map((kind) => (
                                <ModelCapabilityIcon kind={kind} key={kind} />
                              ))}
                            </span>
                            <span className="ai-element-model-selector__selection" aria-hidden="true">
                              {candidate.id === model?.id && <Check size={14} />}
                            </span>
                          </ModelSelectorItem>
                        ))}
                      </ModelSelectorGroup>
                    ))}
                  </ModelSelectorList>
                </ModelSelectorContent>
              </ModelSelector>
            </div>
            {controls.map((control) => (
              <ExtraBodyControlMenu
                control={control}
                key={control.controlId}
                selectedItemIds={effectiveExtraBodySelectedItemIds(
                  control,
                  extraBodySelections[control.controlId],
                )}
                onChange={(selectedItemIds) => setExtraBodySelections((current) => ({
                  ...current,
                  [control.controlId]: selectedItemIds,
                }))}
              />
            ))}
            {model?.config.builtInTools.map((tool) => (
              <span className="ai-chat-tool" key={tool}>
                {tool === "webSearch" ? <Globe2 size={13} /> : <Code2 size={13} />}
                {toolLabel(tool)}
              </span>
            ))}
          </div>
          <div className="ai-chat-composer__actions">
            <Context
              maxTokens={contextLimit}
              trimmedTurns={usageMessage?.usage.trimmedTurns}
              usage={usageMessage?.usage}
              usedTokens={used}
            >
              <ContextTrigger aria-label="查看当前上下文用量" />
              <ContextContent align="end">
                <ContextContentHeader />
                {usageMessage && (
                  <ContextContentBody>
                    <ContextInputUsage />
                    <ContextOutputUsage />
                  </ContextContentBody>
                )}
              </ContextContent>
            </Context>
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
                disabled={
                  !model
                  || (!input.trim() && attachments.length === 0)
                  || isUploading
                  || hasUnsupportedImage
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
