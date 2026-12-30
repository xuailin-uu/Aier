import { invalidateUsage } from "../ai-usage/usage-cache";
import { storedFile } from "./chat-drop-files";
import { detectThreadReferences } from "./thread-references";
import { ListX } from "lucide-react";
import { readPageMetadata, usePageMetadata, usePageValue, runWorkspaceOperation } from "../../lib/workspace-resources";
import { chatBlocked, SideSessions, useChatFileSelection, useChatOwner, useChatView } from "./chat-view";
import { composerDropHandlers, type DroppedFiles, fileDrag } from "../../lib/chat-drag";
import { useStatusBarTargets } from "../../components/shell/use-status-bar-targets";
import { Channel } from "@tauri-apps/api/core";
import Skeleton from "antd/es/skeleton";
import {
  useInfiniteQuery,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import {
  Bot,
  FileArchive,
  Languages,
  LoaderCircle,
  PanelRightClose,
  PanelRightOpen,
  Play,
  SendHorizontal,
  Sparkles,
  Square,
} from "lucide-react";
import {
  type ChangeEvent,
  type ClipboardEvent,
  type KeyboardEvent,
  type ReactNode,
  lazy,
  Suspense,
  useCallback,
  useEffectEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useLocation } from "react-router-dom";
import { claimTrayNewChat, isPendingTrayRoute, settleTrayRoute } from "../../lib/tray-navigation";
import { notificationConversationParam, notificationTeamParam } from "../../lib/task-completion-navigation";
import { createPortal } from "react-dom";
import { toast } from "sonner";

import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui";

import {
  Attachment,
  AttachmentInfo,
  AttachmentPreview,
  AttachmentRemove,
  Attachments,
  Conversation,
  ConversationContent,
  ConversationEmptyState,
  ConversationScrollButton,
  Message,
  MessageContent,
  MessageResponse,
  Shimmer,
  type AttachmentData,
} from "../../components/ai-elements";
import { AgentMessageQueuePanel } from "./AgentMessageQueuePanel";
import { agentMessageQueue, canSteerQueuedMessage, checkRestoredQueue } from "./agent-message-queue";
import { ProjectEntry } from "./project-entry";
import { AiSchedules, useSchedules } from "./AiSchedules";
import { AiChatSidebar, type TeamView } from "./AiChatSidebar";
import type { TeamDraft } from "./team/TeamComposer";
import { AgentScopePicker } from "./AgentScopePicker";
import { ReplyContextMenu } from "./ReplyContextMenu";
import { skillInvocationLabel, stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { appendReplySelection } from "./message-context-actions";
import { AgentQuestionPanel } from "./AgentQuestionPanel";
import { AgentTodoProgress } from "./AgentTodoProgress";
import { isVisibleAgentTool } from "./agent-execution-model";
import { ChatMessageToolbar, renderMessageFailure } from "./ChatMessageToolbar";
import { appendReasoning, reasoningBoundary, restoreReasoning, type ReasoningStream } from "./reasoning-stream";
import { AgentExecution, isGptModel, ReasoningText } from "./AgentThinking";
import { AgentFileChanges } from "./AgentDiffPopover";
import { ChatArtifactsButton } from "./ChatArtifactsButton";
import { UserMessageContent } from "./UserMessageContent";
import { ImageScanningStatus } from "./AgentActivityIcon";
import { ChatStreamSequence } from "./chat-stream-sequence";
import { useChatMcpPage } from "./chat-mcp-page";
import { useAgentProcessDisplay } from "../../stores/agent-process-display";
import { useAgentPreferences } from "../../stores/agent-preferences";
import {
  AiChatCompanionPanel,
  useAiChatCompanionTabs,
} from "./AiChatCompanionPanel";
import type { CompanionTabKind } from "./companion-panel-model";
import { ComposerCommandIcon, ComposerCommandMenu } from "./ComposerCommandMenu";
import { GeneratedImageGallery } from "./GeneratedImageGallery";
import {
  GeneratedImageHistory,
  generatedImageHistoryQueryKey,
} from "./GeneratedImageHistory";
import { ChatAttachmentMenu, KnowledgeSelectionBar } from "./ChatKnowledgeMenu";
import { knowledgeSelectionOf, lastKnowledgeSelection } from "./knowledge-selection";
import { knowledgeReceipts, knowledgeRenderer, type OpenKnowledge } from "./KnowledgeEvidence";
import { messageSources, WebSearchSources } from "./WebSearchSources";
import {
  keepConversationAtBottomAfterSend,
  type ConversationScrollContext,
} from "./conversation-scroll";
import { AgentModelSelector, McpPicker, useAgentMessageDelivery, eligibleDefaultProviders, parseBoundedInteger, providerLabel } from "../ai-settings/chat";
import { PromptPicker } from "../prompts/picker";
import {
  eligibleTranslationProviders,
  translationProviderLabel,
  translationSettingsQueryKey,
} from "../ai-settings/translation-form";
import { CurrentResponseToc, UserMessageLineNav } from "./ConversationNavigation";
import { ComposerParameterControls } from "./ComposerParameterControls";
import { isSendKey, useComposerPreferences } from "./composer-preferences";
import { ContextUsagePopup } from "./ContextUsagePopup";
import {
  attachmentMediaKind,
  attachmentUsage, agentAttachmentAccept, inputFile, EDIT_ATTACHMENT_INPUT_ACCEPT,
  inferAttachmentMediaType,
  pastedAttachmentFiles,
} from "./attachment-media-type";
import { attachmentVideoType } from "../../lib/attachment-video-type";
import { fileBase64 } from "./prepare-chat-files";
import { messageAnchorId } from "./chat-navigation";
import { observeElementNearViewport } from "./image-lazy-visibility";
import {
  appendCachedMessages,
  conversationDisplayOrder,
  reconcileMessageCache,
  emptyMessagePages,
  isAgentChatReply,
  isAgentWebSearch,
  isInterruptedAgentReply,
  mapCachedMessages,
  messageQueryKey,
  stoppedStartState,
  trimCachedMessagePages,
  upsertCachedMessage,
  type MessagePages,
} from "./message-cache";
import { replyGenerationStart } from "./message-time";
import {
  composerCommand,
  composerCommandQuery,
  composerSkillQuery,
  skillPrefix,
  messageCommand,
  matchingComposerCommands,
  planModeInput,
  planModeMarkdown,
  planModeTrigger,
  securityReviewScope,
  securityReviewTrigger,
  webSearchCommandInput,
  type ComposerCommand as ComposerCommandDefinition,
  type ComposerCommandId,
} from "./composer-commands";
import {
  activeExtraBodyControls,
  buildExtraBodySelections,
  effectiveExtraBodySelectedItemIds,
  type ExtraBodySelectionState,
} from "./extra-body-controls";
import {
  chatContextLimit,
  chatUsageTokens,
  selectableChatModels,
} from "./model-options";
import {
  defaultImageGenerationOptions,
  imageControlsFor,
  resolveImageModel,
  selectedImageGenerationOption,
  updateImageGenerationOption,
} from "./image-generation-options";
import { restoreConversationId, ungroupedContainerId } from "./sidebar-model";
import { useAiChatSidebarStore } from "./sidebar-store";
import {
  appendTranslationExchange,
  resolveTranslationRegenerationConfig,
} from "./translation-conversation";
import { isAgentStartInterruption, messageFailureReason, showAiTextGenerationFailureToast, showStartFailure } from "./generation-failure-toast";
import { AppCommandError, commandData, errorMessage } from "../local-terminal/ipc";
import {
  commands,
  type AiChatAttachment,
  type AiChatConversation,
  type AiChatConversationCursor,
  type BranchAiChatRequest,
  type AiChatGroup,
  type CreateAiChatGroupRequest,
  type AiChatGenerationKind,
  type AiModel,
  type AiChatMessage,
  type AiChatMessagePage,
  type AiChatStreamEvent,
  type AiChatTask,
  type StartAiChatGenerationRequest,
  type AiChatView,
  type KnowledgeSelection,
  type AgentQuestionBatch,
  type PromptEntry,
  type TranslationProviderKind,
} from "../../lib/ipc/bindings";

type LiveChatTask = AiChatTask & { preparingSsh?: boolean };

type DraftAttachment = {
  localId: string;
  file: Pick<File, "name" | "type" | "size">;
  videoUpload?: Promise<string> | undefined;
  previewUrl: string | null;
  remote: AiChatAttachment | null;
  uploading: boolean;
};
type ChatStart = {
  request: StartAiChatGenerationRequest;
  attachments: AiChatAttachment[];
  previousMessageId: string | undefined;
};
type PendingMessage = ChatStart & {
  startedAt: number;
  agentExecution: boolean;
  original: AiChatMessage | undefined;
  start?: Promise<AiChatTask>;
  started?: boolean;
  stopping?: boolean;
};
type StoppedStart = { state: "continue" } | ChatStart & {
  state: "unwritten" | "unverified" | "checking";
  assistantMessageId: string | undefined;
};

function latestMessages(conversationId: string) {
  return commandData(commands.listAiChatMessages({ conversationId, beforeSequence: null, limit: messagePageSize }));
}

function discardStoppedStart(starts: Map<string, StoppedStart>, conversationId: string) {
  const start = starts.get(conversationId);
  if (!start) return;
  starts.delete(conversationId);
  if (start.state === "continue") return;
  for (const { id } of start.attachments) {
    void commandData(commands.removeAiChatAttachment({ attachmentId: id })).catch(() => undefined);
  }
}
type PendingTextUpdate = {
  assistantMessageId: string;
  content: string;
  snapshot: boolean;
};
function applyPendingText(message: AiChatMessage, update?: PendingTextUpdate): AiChatMessage {
  if (!update || update.assistantMessageId !== message.id) return message;
  return { ...message, content: update.snapshot ? update.content : message.content + update.content, status: "streaming" };
}

type ComposerSurface = "primary" | "side";
const webPreviewUrl = (url: string) => /^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}\/[a-f0-9-]{36}\/$/.test(url);

const messagePageSize = 30;
const conversationPageSize = 50;
const conversationPreviewKey = ["ai", "chat", "conversation-preview"] as const;
const groupOptions = {
  queryKey: ["ai", "settings-skills", "projects"] as const,
  queryFn: () => commandData(commands.listAiChatGroups()),
};
const messageCacheTimeMs = 10 * 60 * 1_000;
const maxCachedConversations = 5;
const maxCachedPagesPerConversation = 5;

const maxExtraBodySelectionScopes = 64;

async function storedAttachmentImageData(attachmentId: string): Promise<AttachmentData> {
  const preview = await commandData(
    commands.readAiChatAttachment({ attachmentId }),
  );
  if (!preview.dataBase64) throw new Error("图片附件内容为空");
  return {
    id: preview.attachmentId,
    type: "file",
    filename: preview.fileName,
    mediaType: preview.mediaType,
    url: `data:${preview.mediaType};base64,${preview.dataBase64}`,
  };
}

async function imageThumbnailDataUrl(source: string): Promise<string> {
  const image = document.createElement("img");
  image.decoding = "async";
  await new Promise<void>((resolve, reject) => {
    let settled = false;
    const finish = (callback: () => void) => {
      if (settled) return;
      settled = true;
      clearTimeout(timeout);
      image.onload = null;
      image.onerror = null;
      callback();
    };
    const timeout = setTimeout(
      () => finish(() => reject(new Error("生成图片缩略图超时"))),
      15_000,
    );
    image.onload = () => finish(resolve);
    image.onerror = () => finish(() => reject(new Error("图片附件内容无法解码")));
    image.src = source;
  });
  if (image.naturalWidth === 0 || image.naturalHeight === 0) {
    throw new Error("图片附件内容无法解码");
  }
  const maxDimension = 208;
  const scale = Math.min(1, maxDimension / image.naturalWidth, maxDimension / image.naturalHeight);
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
  canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
  const context = canvas.getContext("2d");
  if (!context) throw new Error("无法生成图片缩略图");
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  const thumbnail = canvas.toDataURL("image/webp", 0.78);
  canvas.width = 0;
  canvas.height = 0;
  return thumbnail;
}

function renderTaskQuestions(task: AiChatTask, batch: AgentQuestionBatch) {
  return <AgentQuestionPanel key={batch.id} batch={batch} onAnswer={async action => {
    await commandData(commands.controlAiAgentTask({
      conversationId: task.conversationId, taskId: task.taskId, action,
    }));
  }} />;
}

type StoredMessageAttachmentCardProps = {
  fromAssistant: boolean;
  attachment: AiChatAttachment;
};

const historyImageSkeletonStyles = {
  root: { display: "block", width: "100%", height: "100%" },
  content: { width: "100%", height: "100%" },
} as const;

function videoReader(name: string, id: string, draft?: DraftAttachment) {
  if (!attachmentVideoType(name)) return {};
  return {
    readVideo: async () => draft?.file instanceof File
      ? draft.videoUpload ?? fileBase64(draft.file)
      : (await commandData(commands.readAiChatAttachment({ attachmentId: id }))).dataBase64,
  };
}

function StoredMessageAttachmentCard({
  fromAssistant,
  attachment,
}: StoredMessageAttachmentCardProps) {
  const cardRef = useRef<HTMLDivElement>(null);
  const [isVisible, setIsVisible] = useState(false);
  const [thumbnailUrl, setThumbnailUrl] = useState("");
  const [originalUrl, setOriginalUrl] = useState("");
  const [thumbnailError, setThumbnailError] = useState<string | null>(null);
  const [thumbnailLoading, setThumbnailLoading] = useState(false);
  const [thumbnailRetry, setThumbnailRetry] = useState(0);

  useEffect(() => {
    if (attachment.kind !== "image" || isVisible) return;
    const card = cardRef.current;
    if (!card) {
      setIsVisible(true);
      return;
    }
    return observeElementNearViewport(card, () => setIsVisible(true));
  }, [attachment.kind, isVisible]);

  useEffect(() => {
    if (attachment.kind !== "image" || !isVisible) return;
    let cancelled = false;
    setThumbnailError(null);
    setThumbnailLoading(true);
    void storedAttachmentImageData(attachment.id)
      .then(async (data) => {
        if (cancelled) return;
        // Render the validated original immediately. Canvas compression is an
        // optimization and must not become a prerequisite for showing history.
        setOriginalUrl(data.url);
        setThumbnailUrl(data.url);
        try {
          const url = await imageThumbnailDataUrl(data.url);
          if (!cancelled) setThumbnailUrl(url);
        } catch {
          // The browser can still render formats for which canvas export or
          // eager decoding fails, so retain the already displayed source.
        }
      })
      .catch((error) => {
        if (!cancelled) setThumbnailError(errorMessage(error));
      })
      .finally(() => {
        if (!cancelled) setThumbnailLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [attachment.id, attachment.kind, isVisible, thumbnailRetry]);

  const data: AttachmentData = {
    id: attachment.id,
    type: "file",
    filename: attachment.fileName,
    byteSize: attachment.byteSize,
    ...videoReader(attachment.fileName, attachment.id),
    mediaType: attachment.mediaType,
    url: thumbnailUrl,
    previewUrl: originalUrl || thumbnailUrl,
  };
  const canRetry = attachment.kind === "image" && Boolean(thumbnailError) && !thumbnailLoading;
  const previewProps = canRetry
    ? { onPreview: () => setThumbnailRetry((current) => current + 1) }
    : {};
  const showImageSkeleton =
    attachment.kind === "image" && thumbnailLoading && !thumbnailUrl;
  return (
    <Attachment
      {...(fromAssistant || attachment.kind === "image" ? fileDrag(attachment.fileName, () => storedFile(attachment.id)) : {})}
      aria-busy={showImageSkeleton}
      data={data}
      ref={cardRef}
      title={thumbnailError ?? undefined}
      {...previewProps}
    >
      {showImageSkeleton ? (
        <div
          className="ai-element-attachment__preview ai-chat-history-image-skeleton"
          role="status"
        >
          <Skeleton.Image active styles={historyImageSkeletonStyles} />
          <span className="sr-only">正在加载 {attachment.fileName}</span>
        </div>
      ) : (
        <AttachmentPreview
          aria-label={canRetry ? `重新加载 ${attachment.fileName}` : undefined}
        />
      )}
      <AttachmentInfo />
    </Attachment>
  );
}

function emptyUsage() {
  return { inputTokens: null, outputTokens: null, contextLimit: null, trimmedTurns: 0 };
}

function regeneratedReply(message: AiChatMessage, now: string): AiChatMessage {
  return {
    ...message, createdAt: now, updatedAt: now, status: "streaming", content: "",
    steeringPositions: [], todos: [], toolCalls: [], replySurfaces: [],
    agentFailureCode: null, agentFailureMessage: null, usage: emptyUsage(),
    attachments: message.attachments.filter(attachment => attachment.kind !== "image"),
    webSearch: message.generationKind === "chat" && message.webSearch
      ? { query: message.webSearch.query, status: "searching", results: [] } : null,
  };
}

function usedMessageTokens(message: AiChatMessage): number | null {
  if (message.contextCompression) return message.usage.retainedContextTokens ?? null;
  return chatUsageTokens(message.usage);
}

function renderContextCompressionStatus(message?: AiChatMessage) {
  return (
    <p className="ai-chat-compression-status" id={message ? messageAnchorId(message.id) : undefined} key={message?.id}>
      <span className="ai-chat-command-token"><FileArchive aria-hidden="true" size={14} />压缩</span>
      {!message || message.status === "streaming" ? (
        <Shimmer as="span" className="ai-chat-thinking">正在压缩上下文…</Shimmer>
      ) : message.status === "failed" ? renderMessageFailure(message.agentFailureCode,
        messageFailureReason(message.agentFailureCode, message.agentFailureMessage))
        : message.status === "completed" ? "上下文已压缩" : "上下文压缩未完成"}
    </p>
  );
}

function isCancellationError(error: unknown): boolean {
  return error instanceof AppCommandError && error.detail.code === "ai.cancelled";
}

const chatPaneMinSize = "28.25rem";

function AiChatDivider({ label, disabled }: { label: string; disabled?: boolean }) {
  return (
    <ResizableHandle
      className="ai-chat-workspace__divider"
      aria-label={label}
      disabled={disabled}
    />
  );
}

const loadTeamSpace = () => import("./team/TeamSpace");
const RetryTeamSpace = lazy(loadTeamSpace);
const loadingTeam = <div className="team-loading" role="status">正在加载智能体团队…</div>;

function useTeamSpace(active: boolean) {
  const [module, setModule] = useState<Awaited<ReturnType<typeof loadTeamSpace>> | "retry">();
  useEffect(() => {
    if (!active || module) return;
    let disposed = false;
    void loadTeamSpace().then(
      value => { if (!disposed) setModule(value); },
      () => { if (!disposed) setModule("retry"); },
    );
    return () => { disposed = true; };
  }, [active, module]);
  return module === "retry" ? RetryTeamSpace : module?.default;
}

function AiChatWorkspace({ sidebar, children, saving }: {
  saving: boolean;
  sidebar: ReactNode;
  children: ReactNode;
}) {
  const layoutId = useId();
  const [composing, setComposing] = useState(false);
  useChatOwner(composing);
  const collapsed = useAiChatSidebarStore((state) => state.collapsed);
  const sidebarMinSize = collapsed ? "2.75rem" : "14rem";
  const minWidth = `calc(${sidebarMinSize} + ${chatPaneMinSize} + 1px)`;

  return (
    <div className="ai-chat-workspace" inert={saving} onCompositionStartCapture={() => setComposing(true)}
      onCompositionEndCapture={() => setComposing(false)}>
      <ResizablePanelGroup orientation="horizontal" style={{ minWidth }}>
        <ResizablePanel
          id={`${layoutId}-${collapsed ? "rail" : "list"}`}
          defaultSize={collapsed ? sidebarMinSize : "18rem"}
          minSize={sidebarMinSize}
          maxSize={collapsed ? sidebarMinSize : "45%"}
          groupResizeBehavior="preserve-pixel-size"
        >
          {sidebar}
        </ResizablePanel>
        <AiChatDivider label="调整会话面板宽度" disabled={collapsed} />
        <ResizablePanel minSize={chatPaneMinSize}>{children}</ResizablePanel>
      </ResizablePanelGroup>
    </div>
  );
}

export function AiChatPage() {
  const residency = useChatView();
  if (residency.initial === undefined) {
    if (!residency.visible) return null;
    return residency.error
      ? <div className="empty-panel" role="alert">{residency.error}
          <button type="button" className="button" onClick={residency.retry}>重新读取</button>
        </div>
      : <div className="loading-state" role="status">正在读取会话…</div>;
  }
  return <>
    {residency.error && residency.visible &&
      <div className="empty-panel" role="alert">{residency.error}
        <button type="button" className="button" onClick={residency.retry}>重试交接</button>
      </div>}
    <AiChatContent residency={residency} initial={residency.initial} />
  </>;
}

function AiChatContent({ initial, residency }: {
  initial: AiChatView | null;
  residency: ReturnType<typeof useChatView>;
}) {
  const { visible, saving } = residency;
  const [sideSessions] = useState(() => new SideSessions(initial));
  const statusTarget = useStatusBarTargets("/ai/chat")?.left ?? null;
  const queryClient = useQueryClient();
  const { pathname, search, key: locationKey, state: routeState } = useLocation();
  const [projectEntry] = useState(() => new ProjectEntry());
  const projectIntent = useRef(0);
  // Share the project list with settings. The conversation preview is display
  // data only. Queue ownership and active tasks always come from the host.
  const { data: groups = [] } = useQuery({ ...groupOptions, enabled: false });
  const setGroups = (update: (current: AiChatGroup[]) => AiChatGroup[]) =>
    queryClient.setQueryData<AiChatGroup[]>(groupOptions.queryKey, current => update(current ?? []));
  const [sessions, setSessions] = useState(() =>
    queryClient.getQueryData<AiChatConversation[]>(conversationPreviewKey) ?? []);
  const [conversationNextCursor, setConversationNextCursor] =
    useState<AiChatConversationCursor | null>(null);
  const [conversationHasMore, setConversationHasMore] = useState(false);
  const [loadingConversations, setLoadingConversations] = useState(true);
  const [loadingMoreConversations, setLoadingMoreConversations] = useState(false);
  const [selectedId, setSelectedId] = usePageValue<string | null>("/ai/chat", "conversationId", initial?.conversationId ?? null);
  const [teamDrafts] = useState(() => new Map<string, TeamDraft>(Object.entries(initial?.teamDrafts ?? {})));
  const [teamView, setTeamView] = usePageValue<TeamView>("/ai/chat", "teamView", "projects");
  const TeamSpace = useTeamSpace(teamView !== "projects");
  const [teamSearch, setTeamSearch] = useState("");
  const [teamMount, setTeamMount] = useState<HTMLDivElement | null>(null);
  const [workspaceView, setWorkspaceView] = usePageValue<"conversation" | "creations" | "schedules">(
    "/ai/chat", "workspaceView", "conversation",
  );
  const [input, setInput] = useState(initial?.input ?? "");
  const [activeCommandId, setActiveCommandId] = useState<ComposerCommandId | null>(initial?.command ?? null);
  const [translationMode, setTranslationMode] = useState(initial?.translationMode ?? false);
  const [translationProvider, setTranslationProvider] =
    useState<TranslationProviderKind | null>(initial?.translationProvider ?? null);
  const [translationTargetLanguage, setTranslationTargetLanguage] = useState(initial?.translationTargetLanguage ?? "");
  const [translating, setTranslating] = useState(false);
  const [regeneratingTranslationMessageId, setRegeneratingTranslationMessageId] =
    useState<string | null>(null);
  const [commandMenuDismissed, setCommandMenuDismissed] = useState(false);
  const [selectedCommandId, setSelectedCommandId] = useState<ComposerCommandId | null>(null);
  const [selectedSkillId, setSelectedSkillId] = useState<string | null>(null);
  const commandPermission = useAgentPreferences((state) => state.commandPermission);
  const setCommandPermission = useAgentPreferences((state) => state.setCommandPermission);
  const [promptPickerOpen, setPromptPickerOpen] = useState(false);
  const [mcpPickerOpen, setMcpPickerOpen] = useState(false);
  const selectedMcpPluginIds = useAgentPreferences((state) => state.mcpPluginIds);
  const setSelectedMcpPluginIds = useAgentPreferences((state) => state.setMcpPluginIds);
  const [attachments, setAttachments] = useState<DraftAttachment[]>(() => initial?.attachments.map(remote => ({
    file: { name: remote.fileName, type: remote.mediaType, size: remote.byteSize },
    remote, localId: remote.id, previewUrl: null, uploading: false,
  })) ?? []);
  const [questionPanels, setQuestionPanels] = useState<Record<string, { taskId: string; batch: AgentQuestionBatch }>>({});
  const [activeTasks, setActiveTasks] = useState<Record<string, LiveChatTask>>({});
  const [reconnections, setReconnections] = useState<Record<string, number>>({});
  const [creatingSession, setCreatingSession] = useState(false);
  const [startingIds, setStartingIds] = useState<ReadonlySet<string>>(() => new Set());
  const markStarting = useCallback((id: string, starting: boolean) => {
    setStartingIds(current => {
      if (current.has(id) === starting) return current;
      const next = new Set(current);
      if (starting) next.add(id); else next.delete(id);
      return next;
    });
  }, []);
  const processDisplay = useAgentProcessDisplay();
  const deliveryMode = useAgentMessageDelivery();
  const queuedMessages = useSyncExternalStore(agentMessageQueue.subscribe, agentMessageQueue.snapshot);
  const selectedQueue = useMemo(() => queuedMessages.filter(item => item.conversationId === selectedId), [queuedMessages, selectedId]);
  // UI timing for the latest 60 generations; never infer regeneration time from message creation.
  // Ephemeral provider output stays out of persisted messages and future prompts.
  const [thoughts, setThoughts] = useState<Record<string, ReasoningStream & { conversationId: string; taskId: string }>>({});
  const chatModelsRef = useRef<readonly AiModel[]>([]);
  const generationStartsRef = useRef(new Map<string, number>());
  const rememberGenerationStart = useCallback((messageId: string, startedAt: number) => {
    const starts = generationStartsRef.current;
    starts.delete(messageId);
    starts.set(messageId, startedAt);
    if (starts.size > 60) {
      const activeMessageIds = new Set(Object.values(activeTasksRef.current)
        .map((task) => task.assistantMessageId));
      for (const oldest of starts.keys()) {
        if (oldest !== messageId && !activeMessageIds.has(oldest)) {
          starts.delete(oldest);
          break;
        }
      }
    }
  }, []);
  const [activeComposerSurface, setActiveComposerSurface] =
    useState<ComposerSurface>("primary");
  const [modelMenuSurface, setModelMenuSurface] = useState<ComposerSurface | null>(null);
  const [selectingChatModel, setSelectingChatModel] = useState(false);
  const selectingChatModelRef = useRef(false);
  const [copiedMessageId, setCopiedMessageId] = useState<string | null>(null);
  const {
    activeTabId: activeCompanionTabId,
    replyDraft, projectDraft,
    closeTab: closeCompanionTab,
    openTab: openCompanionTab,
    previewFile,
    openSummaryItem,
    showSources, showKnowledge,
    setActiveTabId: setActiveCompanionTabId,
    tabs: companionTabs,
    updateTab: updateCompanionTab,
  } = useAiChatCompanionTabs(sideSessions);
  const previewBrowser = useRef({ pathname, openCompanionTab });
  useLayoutEffect(() => {
    previewBrowser.current = { pathname, openCompanionTab };
  }, [pathname, openCompanionTab]);
  const [companionView, setCompanionView] = useState<"closed" | "split" | "expanded">(initial?.companionView ?? "closed");
  const companionOpen = companionView !== "closed";
  const [stoppedStarts] = useState(() => new Map<string, StoppedStart>());
  const showingConversation = teamView === "projects" && workspaceView === "conversation";
  const drawingChat = visible && showingConversation;
  useChatMcpPage(visible || queuedMessages.length > 0 || startingIds.size > 0);
  const companionSplit = companionView === "split";
  const companionExpanded = companionView === "expanded";
  const chatViewportRef = useRef<HTMLElement>(null);
  const revealPrimaryOnSplit = useRef(false);
  const sidebarToggleRef = useRef<HTMLButtonElement>(null);
  const focusSidebarToggle = useRef(false);
  useLayoutEffect(() => {
    const viewport = chatViewportRef.current;
    if (companionSplit && viewport) {
      viewport.scrollLeft = revealPrimaryOnSplit.current ? 0 : viewport.scrollWidth;
      revealPrimaryOnSplit.current = false;
    }
  }, [companionSplit]);
  useLayoutEffect(() => {
    if (focusSidebarToggle.current) {
      sidebarToggleRef.current?.focus({ preventScroll: true });
      focusSidebarToggle.current = false;
    }
  }, [companionOpen]);
  const [imageModelId, setImageModelId] = useState<string | null>(initial?.imageModelId ?? null);
  const [imageOptionsByModel, setImageOptionsByModel] = useState<Record<string, typeof defaultImageGenerationOptions>>(initial?.imageOptions ?? {});
  const [extraBodySelectionsByScope, setExtraBodySelectionsByScope] = useState<Record<string, ExtraBodySelectionState>>(initial?.extraBody ?? {});
  const [conversationStage, setConversationStage] = useState<HTMLDivElement | null>(null);
  const conversationScrollContextRef = useRef<ConversationScrollContext>(null);
  const primaryFileInputRef = useRef<HTMLInputElement>(null);
  const selectFiles = useChatFileSelection();
  const composerTextareaRefs = useRef<Partial<Record<ComposerSurface, HTMLTextAreaElement | null>>>({});
  const primaryComposerRef = useRef<HTMLFormElement>(null);
  const sideComposerRef = useRef<HTMLFormElement>(null);
  const pendingComposerFocusRef = useRef<ComposerSurface | null>(null);
  const loadEarlierRef = useRef<HTMLDivElement>(null);
  const pendingScrollAnchorRef = useRef<{ scrollHeight: number; scrollTop: number } | null>(null);
  const attachmentsRef = useRef<DraftAttachment[]>([]);
  const pendingRef = useRef<Record<string, PendingMessage>>({});
  const pendingStopConversationIdsRef = useRef<Set<string>>(new Set());
  const [streamSequence] = useState(() => new ChatStreamSequence());
  const [subscriptionRevision, setSubscriptionRevision] = useState(0);
  const stoppedTaskIdsRef = useRef<Set<string>>(new Set());
  const shownFailures = useRef(new Set<string>());
  const didRestoreReceipts = useRef(false);
  const directChannels = useRef(new Map<string, { conversationId: string; channel: Channel<AiChatStreamEvent> }>());
  const regeneratingMessageIdsRef = useRef<Set<string>>(new Set());
  const activeTasksRef = useRef<Record<string, LiveChatTask>>({});
  const conversationPageLoadingRef = useRef(false);
  const pendingTextUpdatesRef = useRef<Map<string, PendingTextUpdate>>(new Map());
  const [recentConversationIdsRef] = useState(() =>
    readPageMetadata("/ai/chat", "recentMessages", { current: [] as string[] }));
  usePageMetadata("/ai/chat", "recentMessages", recentConversationIdsRef);
  const streamRenderFrameRef = useRef<number | null>(null);
  const selectedIdRef = useRef<string | null>(selectedId);
  const mountedRef = useRef(true);
  const creatingSessionRef = useRef<{ groupId: string | null; finished: Promise<void> } | null>(null);
  const discardedDraftsRef = useRef<Set<string>>(new Set());
  const copyResetTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const setLastActiveConversationId = useAiChatSidebarStore(
    (state) => state.setLastActiveConversationId,
  );
  const removeConversationMetadata = useAiChatSidebarStore((state) => state.removeConversation);

  const modelsQuery = useQuery({
    queryKey: ["ai", "models"],
    enabled: visible,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const translationSettingsQuery = useQuery({
    queryKey: translationSettingsQueryKey,
    enabled: visible,
    queryFn: () => commandData(commands.getTranslationSettings()),
    staleTime: 30_000,
  });
  const chatModels = useMemo(
    () => selectableChatModels(modelsQuery.data ?? []),
    [modelsQuery.data],
  );
  const imageModels = useMemo(() => (modelsQuery.data ?? []).filter(candidate =>
    candidate.purpose === "imageGeneration"), [modelsQuery.data]);
  const eligibleTranslationProviderConfigs = useMemo(
    () => eligibleTranslationProviders(translationSettingsQuery.data?.providers ?? []),
    [translationSettingsQuery.data?.providers],
  );
  const selected = sessions.find((session) => session.id === selectedId) ?? null;
  const selectedGroup = groups.find(group => group.id === selected?.groupId);
  const remoteProject = !!selectedGroup?.remoteProjectDirectory;
  const activeProject = workspaceView === "conversation"
    ? selectedGroup?.id
    : undefined;
  useEffect(() => {
    if (!drawingChat) return;
    void commands.prepareAiChatMemory(selectedId ?? null).catch(() => undefined);
  }, [drawingChat, selectedId, activeProject, selectedGroup?.projectDirectory]);
  useEffect(() => {
    if (drawingChat && activeProject) {
      void projectEntry.enter(activeProject, selectedIdRef.current).catch(() => undefined);
    } else {
      projectEntry.leave();
    }
  }, [drawingChat, activeProject, projectEntry]);
  useEffect(() => {
    if (!drawingChat) {
      projectIntent.current++;
      projectEntry.leave();
    }
  }, [drawingChat, projectEntry]);
  useEffect(() => () => {
    projectIntent.current++;
    projectEntry.leave();
  }, [projectEntry]);

  const messagesQuery = useInfiniteQuery({
    queryKey: messageQueryKey(selectedId ?? "none"),
    enabled: drawingChat && Boolean(selectedId),
    initialPageParam: null as number | null,
    queryFn: async ({ pageParam, direction }): Promise<AiChatMessagePage> =>
      commandData(
        commands.listAiChatMessages({
          conversationId: selectedId ?? "",
          // Refetch starts at the oldest stored pageParam. Only an explicit
          // backward pagination request should use that cursor.
          beforeSequence: direction === "backward" ? pageParam : null,
          limit: messagePageSize,
        }),
      ),
    getPreviousPageParam: (firstPage) =>
      firstPage.hasMore ? firstPage.nextBeforeSequence ?? undefined : undefined,
    getNextPageParam: () => undefined,
    staleTime: 5 * 60 * 1_000,
    gcTime: messageCacheTimeMs,
  });
  const selectedMessages = useMemo(
    () => conversationDisplayOrder(messagesQuery.data?.pages ?? []),
    [messagesQuery.data],
  );
  const storedMessages = useMemo(
    () => messagesQuery.data?.pages.flatMap(page => page.items) ?? [],
    [messagesQuery.data],
  );
  const [draftKnowledge, setDraftKnowledge] = useState<KnowledgeSelection>();
  const preference = useAiChatSidebarStore(state => selectedId ? state.knowledgeByConversation[selectedId] : undefined);
  const saveKnowledge = useAiChatSidebarStore(state => state.setKnowledge);
  const knowledge = useMemo(() => {
    if (!selectedId) return draftKnowledge;
    if (preference !== undefined) return preference ?? undefined;
    if (initial?.conversationId === selectedId && initial?.knowledge) return initial.knowledge;
    return lastKnowledgeSelection(storedMessages, selectedId);
  }, [draftKnowledge, initial, preference, selectedId, storedMessages]);
  useEffect(() => {
    // Pin a restored legacy selection before older pages leave the query cache.
    if (selectedId && preference === undefined && knowledge) saveKnowledge(selectedId, knowledge);
  }, [knowledge, preference, saveKnowledge, selectedId]);
  const setKnowledge = (selection: KnowledgeSelection | undefined) => {
    if (selectedId) saveKnowledge(selectedId, selection);
    else setDraftKnowledge(selection);
  };
  useEffect(() => { chatModelsRef.current = chatModels; }, [chatModels]);
  useEffect(() => {
    if (!visible || !initial?.recent?.length || !modelsQuery.isSuccess || didRestoreReceipts.current) return;
    didRestoreReceipts.current = true;
    const restored: typeof thoughts = {};
    for (const receipt of initial.recent) {
      const { taskId, conversationId, assistantMessageId, modelConfigId, thought, failure } = receipt;
      // Regeneration can use the same message ID. Only the most recent turn
      // for it is relevant, and an active stream always wins over history.
      delete restored[assistantMessageId];
      if (failure && !shownFailures.current.has(taskId)) {
        shownFailures.current.add(taskId);
        if (failure.generationKind === "chat") showAiTextGenerationFailureToast(failure);
        else toast.error(failure.message);
      }
      if (!thought || activeTasksRef.current[conversationId]?.assistantMessageId === assistantMessageId) continue;
      const model = chatModels.find(candidate => candidate.id === modelConfigId)
        ?? chatModels.find(candidate => candidate.isDefault) ?? chatModels[0];
      const stream = restoreReasoning(thought, isGptModel(model?.modelId));
      if (stream && !stream.draft) restored[assistantMessageId] = { ...stream, conversationId, taskId };
    }
    if (Object.values(restored).some(stream => stream.incomplete)) {
      toast.warning("重接缓存容量不足，部分历史思考过程不完整");
    }
    setThoughts(current => ({ ...restored, ...current }));
  }, [visible, initial, chatModels, modelsQuery.isSuccess]);
  const model =
    chatModels.find((candidate) => candidate.id === selected?.modelConfigId) ??
    chatModels.find((candidate) => candidate.isDefault) ??
    chatModels[0] ??
    null;
  const imageModel = resolveImageModel(imageModels, imageModelId);
  const imageProtocol = imageModel?.config.imageProtocol ?? "openAi";
  const imageOptionKey = imageModel ? imageModel.id + ":" + imageProtocol : "";
  const imageGenerationOptions = imageOptionsByModel[imageOptionKey] ?? defaultImageGenerationOptions;
  const imageGenerationControls = imageControlsFor(imageProtocol,
    (imageModel?.config.extraBodyParameters ?? []).map(item => item.key));
  const activeCommand = composerCommand(activeCommandId);
  const reviewScope = activeCommandId !== "planMode"
    ? activeCommandId === "securityReview" ? input : securityReviewScope(input)
    : null;
  const planInput = reviewScope === null
    ? activeCommandId === "planMode" ? input.trim() : planModeInput(input)
    : null;
  const isImageCommand = activeCommand?.generationKind === "imageGeneration";
  const supportsKnowledge = !translationMode && !isImageCommand && activeCommandId !== "contextCompression";
  const pickerModel = isImageCommand ? imageModel : model;
  const pickerModels = isImageCommand ? imageModels : chatModels;
  const commandQuery = activeCommand || translationMode ? null : composerCommandQuery(input);
  const commandMatches = useMemo(
    () => matchingComposerCommands(commandQuery ?? ""),
    [commandQuery],
  );
  const extraBodySelectionScope = selected && model ? `${selected.id}:${model.id}` : null;
  const extraBodySelectionState = extraBodySelectionScope
    ? extraBodySelectionsByScope[extraBodySelectionScope] ?? {}
    : {};
  const extraBodyControls = useMemo(
    () => activeExtraBodyControls(model?.config.extraBodyParameters ?? [], extraBodySelectionState),
    [extraBodySelectionState, model?.config.extraBodyParameters],
  );
  const imageSelectionScope = selected && imageModel ? selected.id + ":" + imageModel.id : null;
  const imageSelectionState = imageSelectionScope ? extraBodySelectionsByScope[imageSelectionScope] ?? {} : {};
  const imageExtraControls = activeExtraBodyControls(imageModel?.config.extraBodyParameters ?? [], imageSelectionState);
  const pickerScope = isImageCommand ? imageSelectionScope : extraBodySelectionScope;
  const providers = useQuery({ queryKey: ["ai", "providers"], queryFn: () => commandData(commands.listAiProviders()) });
  const format = providers.data?.find(provider => provider.id === model?.providerId)?.apiFormat;
  const usageFor = (files: DraftAttachment["file"][]) => attachmentUsage(files.map(inputFile), isImageCommand, format, model?.config.capabilities.supportsVision);
  const attachmentStatus = usageFor(attachments.map(item => item.file));
  const [preparing, setPreparing] = useState(false);
  const isUploading = preparing || attachments.some((item) => item.uploading);
  const activeTask = selected ? activeTasks[selected.id] : undefined;
  const pendingTask = selected ? pendingRef.current[selected.id] : undefined;
  const runningAgent = activeTask?.agentExecution ?? pendingTask?.agentExecution ?? false;
  const isGenerating = Boolean(activeTask)
    || Boolean(selectedId && startingIds.has(selectedId));
  const canUseCommands = (!isGenerating || runningAgent) && !translating;
  const activeAgentModelId = runningAgent ? activeTask?.modelConfigId ?? pendingTask?.request.modelConfigId ?? null : undefined;
  const queuedModelId = model?.id ?? null;
  const skill = !activeCommand && !translationMode
    && (/\s/u.test(input.trimStart()) || input.trimStart().startsWith("$user/")) ? skillPrefix(input) : "";
  const searchMode = !translationMode && (activeCommandId === "webSearch"
    || (!activeCommandId && canUseCommands && input.trimStart().startsWith("/") && webSearchCommandInput(input).webSearchEnabled));
  const standaloneCommand = activeCommand || translationMode || reviewScope !== null || planInput !== null || searchMode;
  const lastMessage = selectedMessages.at(-1);
  const stoppedStart = selected && stoppedStarts.get(selected.id);
  const canContinue = selected && !isGenerating && !translating && !isUploading && !standaloneCommand
    && !input.trim() && !attachments.length && (stoppedStart || (lastMessage?.conversationId === selected.id
      && isInterruptedAgentReply(lastMessage.sourceReply ?? lastMessage, selectedMessages.at(-2), remoteProject)));
  const steerOnSubmit = deliveryMode === "immediate"
    && !standaloneCommand
    && canSteerQueuedMessage(
      { content: input, modelConfigId: queuedModelId, knowledge },
      activeAgentModelId === undefined ? queuedModelId : activeAgentModelId,
    );
  const searchSettings = useQuery({
    queryKey: ["ai", "web-search-settings"],
    queryFn: () => commandData(commands.getWebSearchSettings()),
    enabled: visible && searchMode,
  });
  const [engine, setEngine] = useState("default");
  const [limitDraft, setLimitDraft] = useState<string | null>(null);
  useEffect(() => {
    setEngine("default");
    setLimitDraft(null);
  }, [selected?.id, searchMode]);
  const engines = eligibleDefaultProviders(searchSettings.data?.providers ?? []);
  const defaultEngine = searchSettings.data?.defaultProvider;
  const searchProvider = engines.find(item => item.provider === engine)?.provider;
  const searchLimit = limitDraft === null ? undefined : parseBoundedInteger(limitDraft, 1, 20);
  const skillQuery = selected?.agentMode && !activeCommand && !translationMode ? composerSkillQuery(input) : null;
  const skillMenuOpen = skillQuery !== null && !commandMenuDismissed && canUseCommands;
  const installedSkills = useQuery({
    queryKey: ["ai-chat", "installed-skills", selected?.id, selectedGroup?.projectDirectory, selected?.additionalDirectory],
    enabled: visible && skillMenuOpen,
    queryFn: () => selected ? commandData(commands.listAiInstalledSkills(selected.id)) : Promise.resolve([]),
    gcTime: 60_000,
    retry: false,
  });
  const skillMatches = useMemo(() => installedSkills.data?.filter(skill =>
    [skill.id, skill.name, skill.description].some(value => value.toLowerCase().includes(skillQuery ?? ""))
  ).slice(0, 50) ?? [], [installedSkills.data, skillQuery]);
  const highlightedSkill = skillMatches.find(skill => skill.id === selectedSkillId) ?? skillMatches[0];
  const commandMenuOpen =
    commandQuery !== null
    && !commandMenuDismissed
    && canUseCommands
    && Boolean(selected);

  useLayoutEffect(() => {
    const surface = pendingComposerFocusRef.current;
    if (!surface) return;
    const textarea = composerTextareaRefs.current[surface];
    pendingComposerFocusRef.current = null;
    if (!textarea) return;
    textarea.focus();
    textarea.setSelectionRange(input.length, input.length);
  }, [input, promptPickerOpen]);

  useEffect(() => {
    attachmentsRef.current = attachments;
  }, [attachments]);

  useEffect(() => {
    selectedIdRef.current = selectedId;
    setPromptPickerOpen(false);
    setMcpPickerOpen(false);
  }, [selectedId]);

  useEffect(() => {
    const settings = translationSettingsQuery.data;
    if (!settings) return;
    const current = eligibleTranslationProviderConfigs.find(
      (provider) => provider.provider === translationProvider,
    );
    const preferred = eligibleTranslationProviderConfigs.find(
      (provider) => provider.provider === settings.defaultProvider,
    );
    const nextProvider = current ?? preferred ?? eligibleTranslationProviderConfigs[0] ?? null;
    if (nextProvider?.provider !== translationProvider) {
      setTranslationProvider(nextProvider?.provider ?? null);
    }
    const supportedTargets = nextProvider?.capabilities.targetLanguages ?? [];
    const configuredTarget = translationTargetLanguage || settings.defaultTargetLanguage;
    if (!supportedTargets.some((language) => language.code === configuredTarget)) {
      const defaultTarget = supportedTargets.some(
        (language) => language.code === settings.defaultTargetLanguage,
      )
        ? settings.defaultTargetLanguage
        : supportedTargets[0]?.code ?? "";
      if (defaultTarget !== translationTargetLanguage) {
        setTranslationTargetLanguage(defaultTarget);
      }
    } else if (!translationTargetLanguage) {
      setTranslationTargetLanguage(configuredTarget);
    }
  }, [
    eligibleTranslationProviderConfigs,
    translationProvider,
    translationSettingsQuery.data,
    translationTargetLanguage,
  ]);

  useEffect(() => {
    if (!selectedId) return;
    const previousConversationId = recentConversationIdsRef.current[0];
    if (previousConversationId && previousConversationId !== selectedId) {
      trimCachedMessagePages(
        queryClient,
        previousConversationId,
        maxCachedPagesPerConversation,
      );
    }
    const recent = [
      selectedId,
      ...recentConversationIdsRef.current.filter((conversationId) => conversationId !== selectedId),
    ];
    const evicted = recent.slice(maxCachedConversations);
    recentConversationIdsRef.current = recent.slice(0, maxCachedConversations);
    if (evicted.length) {
      const removed = new Set(evicted);
      setThoughts(current => Object.fromEntries(Object.entries(current)
        .filter(([, thought]) => !removed.has(thought.conversationId) || activeTasksRef.current[thought.conversationId])));
    }
    for (const conversationId of evicted) {
      queryClient.removeQueries({ queryKey: messageQueryKey(conversationId), exact: true });
    }
  }, [queryClient, recentConversationIdsRef, selectedId]);

  useEffect(() => {
    if (!commandMenuOpen) {
      setSelectedCommandId(null);
      return;
    }
    setSelectedCommandId((current) =>
      current && commandMatches.some((command) => command.id === current)
        ? current
        : commandMatches[0]?.id ?? null,
    );
  }, [commandMatches, commandMenuOpen]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (streamRenderFrameRef.current !== null) {
        window.cancelAnimationFrame(streamRenderFrameRef.current);
        streamRenderFrameRef.current = null;
      }
      pendingTextUpdatesRef.current.clear();
      regeneratingMessageIdsRef.current.clear();
      for (const id of stoppedStarts.keys()) discardStoppedStart(stoppedStarts, id);
      if (copyResetTimerRef.current) clearTimeout(copyResetTimerRef.current);
      // Removing a draft is an explicit user action. A view handoff only
      // releases the WebView blobs. Rust owns the existing staged attachments.
      for (const attachment of attachmentsRef.current) {
        if (attachment.previewUrl) URL.revokeObjectURL(attachment.previewUrl);
      }
    };
  }, [stoppedStarts]);

  useEffect(() => {
    if (!visible || !initial?.attachments.length) return;
    let disposed = false;
    // Reload previews one at a time without reuploading or creating new grants.
    void (async () => {
      for (const attachment of initial.attachments) {
        if (disposed) return;
        const present = () => attachmentsRef.current.some(item => item.remote?.id === attachment.id && !item.previewUrl);
        if (attachment.kind !== "image" || !present()) continue;
        try {
          const file = await storedFile(attachment.id);
          if (disposed || !present()) continue;
          const previewUrl = URL.createObjectURL(file);
          setAttachments(items => items.map(item => item.remote?.id === attachment.id ? { ...item, previewUrl } : item));
        } catch (reason) { if (!disposed) toast.warning(errorMessage(reason)); }
      }
    })();
    return () => { disposed = true; };
  }, [initial, visible]);

  const replaceConversation = useCallback((updated: AiChatConversation) => {
    setSessions((current) =>
      current.map((session) =>
        session.id === updated.id ? updated : session,
      ),
    );
  }, []);

  const refreshConversations = useCallback(async () => {
    const page = await commandData(
      commands.listAiChatConversations({
        cursor: null,
        includeConversationId: selectedIdRef.current,
        limit: conversationPageSize,
      }),
    );
    setSessions(page.included ? [...page.items, page.included] : page.items);
    setConversationNextCursor(page.nextCursor);
    setConversationHasMore(page.hasMore);
  }, []);

  const onScheduleChanged = useCallback((id: string) => {
    void refreshConversations().catch(error => toast.error(errorMessage(error)));
    void queryClient.invalidateQueries({ queryKey: messageQueryKey(id) });
    if (id === selectedIdRef.current) setSubscriptionRevision(revision => revision + 1);
  }, [queryClient, refreshConversations]);
  const schedules = useSchedules(onScheduleChanged, visible);

  const loadMoreConversations = useCallback(async () => {
    if (
      conversationPageLoadingRef.current ||
      !conversationHasMore ||
      !conversationNextCursor
    ) return;
    conversationPageLoadingRef.current = true;
    setLoadingMoreConversations(true);
    try {
      const page = await commandData(
        commands.listAiChatConversations({
          cursor: conversationNextCursor,
          includeConversationId: null,
          limit: conversationPageSize,
        }),
      );
      setSessions((current) => {
        const known = new Set(current.map((session) => session.id));
        return [...current, ...page.items.filter((session) => !known.has(session.id))];
      });
      setConversationNextCursor(page.nextCursor);
      setConversationHasMore(page.hasMore);
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      conversationPageLoadingRef.current = false;
      setLoadingMoreConversations(false);
    }
  }, [conversationHasMore, conversationNextCursor]);

  const releaseActiveTask = useCallback((conversationId: string) => {
    setActiveTasks((current) => {
      if (!(conversationId in current)) return current;
      const next = { ...current };
      delete next[conversationId];
      return next;
    });
    setReconnections(current => {
      if (!(conversationId in current)) return current;
      const next = { ...current };
      delete next[conversationId];
      return next;
    });
    setQuestionPanels(current => {
      const next = { ...current };
      delete next[conversationId];
      return next;
    });
    delete activeTasksRef.current[conversationId];
    markStarting(conversationId, false);
  }, [markStarting]);

  const rememberFinishedTask = useCallback((taskId: string) => {
    invalidateUsage(queryClient);
    streamSequence.finish(taskId);
    directChannels.current.delete(taskId);
    const finished = stoppedTaskIdsRef.current;
    finished.add(taskId);
    if (finished.size > 64) {
      const oldest = finished.values().next().value;
      if (oldest) finished.delete(oldest);
    }
  }, [queryClient, streamSequence]);

  const settleCancelledTask = useCallback((
    conversationId: string,
    taskId?: string,
    assistantMessageId?: string,
  ) => {
    const live = activeTasksRef.current[conversationId];
    if (taskId && (stoppedTaskIdsRef.current.has(taskId) || (live && live.taskId !== taskId))) return;
    agentMessageQueue.hold(conversationId);
    if (taskId) rememberFinishedTask(taskId);
    const settledAssistantMessageId = assistantMessageId
      ?? activeTasksRef.current[conversationId]?.assistantMessageId;
    if (settledAssistantMessageId) {
      regeneratingMessageIdsRef.current.delete(settledAssistantMessageId);
    }
    const pendingText = pendingTextUpdatesRef.current.get(conversationId);
    pendingTextUpdatesRef.current.delete(conversationId);
    delete pendingRef.current[conversationId];
    const updatedAt = new Date().toISOString();
    mapCachedMessages(queryClient, conversationId, (message) =>
      message.role === "assistant" && message.status === "streaming"
        ? { ...applyPendingText(message, pendingText), status: "cancelled", updatedAt,
            toolCalls: message.toolCalls.map((call) => call.status === "running" ? { ...call, status: "interrupted" } : call),
          }
        : message,
    );
    setSessions((current) =>
      current.map((session) =>
        session.id === conversationId
          ? { ...session, updatedAt }
          : session,
      ),
    );
    releaseActiveTask(conversationId);
  }, [queryClient, releaseActiveTask, rememberFinishedTask]);

  const flushPendingTextUpdates = useCallback(() => {
    if (streamRenderFrameRef.current !== null) {
      window.cancelAnimationFrame(streamRenderFrameRef.current);
      streamRenderFrameRef.current = null;
    }
    const updates = pendingTextUpdatesRef.current;
    if (updates.size === 0) return;
    pendingTextUpdatesRef.current = new Map();
    for (const [conversationId, update] of updates) {
      mapCachedMessages(queryClient, conversationId, (message) => applyPendingText(message, update));
    }
  }, [queryClient]);

  const scheduleTextUpdate = useCallback((
    conversationId: string,
    assistantMessageId: string,
    delta: string,
    snapshot: boolean,
  ) => {
    const pending = pendingTextUpdatesRef.current.get(conversationId);
    pendingTextUpdatesRef.current.set(conversationId, snapshot
      ? { assistantMessageId, content: delta, snapshot: true }
      : {
          assistantMessageId,
          content: `${pending?.content ?? ""}${delta}`,
          snapshot: pending?.snapshot ?? false,
        });
    if (streamRenderFrameRef.current === null) {
      streamRenderFrameRef.current = window.requestAnimationFrame(flushPendingTextUpdates);
    }
  }, [flushPendingTextUpdates]);

  const handleStreamEvent = useCallback((event: AiChatStreamEvent) => {
    const { conversationId, payload } = event;
    if (!mountedRef.current || (stoppedTaskIdsRef.current.has(event.taskId) && payload.type !== "titleUpdated")) return;
    // Title events consume a sequence while streaming, and can also arrive after completion.
    const action = streamSequence.accept(event.taskId, event.sequence, payload.type === "started");
    if (action === "resubscribe") setSubscriptionRevision(value => value + 1);
    if (action !== "deliver" && payload.type !== "titleUpdated") return;
    if (payload.type === "started") {
      setThoughts(current => {
        const id = payload.task.assistantMessageId;
        if (!current[id] || current[id].taskId === event.taskId) return current;
        const next = { ...current };
        delete next[id];
        return next;
      });
      activeTasksRef.current = {
        ...activeTasksRef.current,
        [conversationId]: payload.task,
      };
      setActiveTasks((current) => ({ ...current, [conversationId]: payload.task }));
      markStarting(conversationId, false);
      if (pendingStopConversationIdsRef.current.delete(conversationId)) {
        void commandData(commands.cancelAiChatTask({ conversationId }))
          .then(() => {
            if (mountedRef.current) {
              settleCancelledTask(
                conversationId,
                payload.task.taskId,
                payload.task.assistantMessageId,
              );
            }
          })
          .catch((error) => {
            if (mountedRef.current) toast.error(errorMessage(error));
          });
      }
      const pending = pendingRef.current[conversationId];
      const original = pending?.original;
      if (pending && !pending.started && original?.id === payload.task.assistantMessageId) {
        regeneratingMessageIdsRef.current.add(original.id);
        generationStartsRef.current.delete(original.id);
        const regeneratedAt = new Date(pending.startedAt).toISOString();
        mapCachedMessages(queryClient, conversationId, candidate => {
          if (candidate.id === original.id) return regeneratedReply(candidate, regeneratedAt);
          if (candidate.id === payload.task.userMessageId) return { ...candidate, createdAt: regeneratedAt, updatedAt: regeneratedAt };
          return candidate;
        });
        if (original.attachments.some(attachment => attachment.kind === "image")) {
          void queryClient.invalidateQueries({ queryKey: generatedImageHistoryQueryKey });
        }
      }
      if (pending) pending.started = true;
      if (payload.task.agentExecution && !generationStartsRef.current.has(payload.task.assistantMessageId)) {
        if (pending) rememberGenerationStart(payload.task.assistantMessageId, pending.startedAt);
      }
      const cached = queryClient.getQueryData<MessagePages>(messageQueryKey(conversationId));
      const knownMessages = cached?.pages.flatMap((page) => page.items) ?? [];
      let nextSequence = knownMessages.reduce(
        (maximum, message) => Math.max(maximum, message.sequence),
        -1,
      ) + 1;
      const now = new Date().toISOString();
      const additions: AiChatMessage[] = [];
      if (pending && !original && !knownMessages.some((message) => message.id === payload.task.userMessageId)) {
        additions.push({
          id: payload.task.userMessageId,
          conversationId,
          sequence: nextSequence++,
          role: "user",
          status: "completed",
          generationKind: pending.request.generationKind ?? "chat",
          contextCompression: payload.task.contextCompression,
          content: pending.request.content,
          attachments: pending.attachments,
          webSearch: null,
          toolCalls: [],
          usage: emptyUsage(),
          createdAt: now,
          updatedAt: now,
        });
      }
      if (!knownMessages.some((message) => message.id === payload.task.assistantMessageId)) {
        additions.push({
          id: payload.task.assistantMessageId,
          conversationId,
          sequence: nextSequence++,
          role: "assistant",
          status: "streaming",
          generationKind: payload.task.generationKind,
          contextCompression: payload.task.contextCompression,
          content: "",
          attachments: [],
          toolCalls: [],
          mcpSelected: !!pending?.request.mcpPluginIds?.length,
          webSearch: pending?.request.webSearchEnabled
            ? { query: pending.request.content, status: "searching", results: [] }
            : null,
          usage: emptyUsage(),
          createdAt: now,
          updatedAt: now,
        });
      }
      appendCachedMessages(queryClient, conversationId, additions);
      setSessions((current) =>
        current.map((session) =>
          session.id === conversationId
            ? {
                ...session,
                messageCount: Math.max(session.messageCount, nextSequence),
                updatedAt: now,
              }
            : session,
        ),
      );
      return;
    }
    if (payload.type === "reconnecting") {
      if (activeTasksRef.current[conversationId]?.taskId === event.taskId) {
        setReconnections(current => ({ ...current, [conversationId]: payload.attempt }));
      }
      return;
    }
    if (payload.type === "agentState" || payload.type === "sshPreparation") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const updated = payload.type === "agentState"
        ? { ...task, status: payload.status }
        : { ...task, preparingSsh: payload.active };
      activeTasksRef.current[conversationId] = updated;
      setActiveTasks((current) => ({ ...current, [conversationId]: updated }));
      return;
    }
    if (payload.type === "questionPanel") {
      if (activeTasksRef.current[conversationId]?.taskId !== event.taskId) return;
      setQuestionPanels(current => {
        const next = { ...current };
        if (payload.batch) next[conversationId] = { taskId: event.taskId, batch: payload.batch };
        else delete next[conversationId];
        return next;
      });
      return;
    }
    if (payload.type === "todoSnapshot") {
      const task = activeTasksRef.current[conversationId];
      if (task?.taskId !== event.taskId) return;
      mapCachedMessages(queryClient, conversationId, (message) => message.id === task.assistantMessageId
        ? { ...message, todos: payload.todos } : message);
      return;
    }
    if (payload.type === "replySurfaceSnapshot") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const pendingText = pendingTextUpdatesRef.current.get(conversationId);
      pendingTextUpdatesRef.current.delete(conversationId);
      mapCachedMessages(queryClient, conversationId, message => message.id === task.assistantMessageId
        ? { ...applyPendingText(message, pendingText), replySurfaces: payload.replySurfaces } : message);
      return;
    }
    if (payload.type === "reasoningSnapshot") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const id = task.assistantMessageId;
      const selectedModel = chatModelsRef.current.find(candidate => candidate.id === task.modelConfigId)
        ?? chatModelsRef.current.find(candidate => candidate.isDefault) ?? chatModelsRef.current[0];
      const draft = isGptModel(selectedModel?.modelId);
      if (payload.thought.incomplete) toast.warning("本轮思考过程超过重接缓存容量，保留的过程不完整");
      setThoughts(current => {
        const value = restoreReasoning(payload.thought, draft, current[id]?.taskId === event.taskId ? current[id] : undefined);
        const next = { ...current };
        if (value) next[id] = { ...value, conversationId, taskId: event.taskId };
        else delete next[id];
        return next;
      });
      return;
    }
    if (payload.type === "reasoningDelta") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const id = task.assistantMessageId;
      const selectedModel = chatModelsRef.current.find(m => m.id === task.modelConfigId)
        ?? chatModelsRef.current.find(m => m.isDefault) ?? chatModelsRef.current[0];
      const gpt = isGptModel(selectedModel?.modelId);
      const cachedPages = queryClient.getQueryData<MessagePages>(messageQueryKey(conversationId));
      const cachedMessage = cachedPages?.pages.flatMap(page => page.items).find(item => item.id === id);
      const pendingText = pendingTextUpdatesRef.current.get(conversationId);
      const textOffsetUtf16 = pendingText?.assistantMessageId === id
        ? (pendingText.snapshot ? pendingText.content.length : (cachedMessage?.content.length ?? 0) + pendingText.content.length)
        : (cachedMessage?.content.length ?? 0);
      const toolCount = cachedMessage?.toolCalls.length ?? 0;
      setThoughts(current => ({ ...current, [id]: {
        ...appendReasoning(current[id]?.taskId === event.taskId ? current[id] : undefined,
          payload.delta, gpt, { toolCount, textOffsetUtf16 }),
        conversationId, taskId: event.taskId,
      } }));
      return;
    }
    if (payload.type === "toolCalls" || payload.type === "textDelta") {
      const task = activeTasksRef.current[conversationId];
      if (task?.taskId === event.taskId) {
        const id = task.assistantMessageId;
        setThoughts(current => {
          const prior = current[id];
          if (!prior || prior.taskId !== event.taskId) return current;
          const next = reasoningBoundary(prior);
          return next && next !== prior ? { ...current, [id]: { ...prior, ...next } } : current;
        });
      }
    }
    if (payload.type === "toolCalls") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const cached = queryClient.getQueryData<MessagePages>(messageQueryKey(conversationId));
      const previous = cached?.pages.flatMap(page => page.items).find(item => item.id === task.assistantMessageId);
      const completed = new Set(previous?.toolCalls.filter(call => call.status === "completed").map(call => call.id));
      const newCompletions = event.replay ? [] : payload.calls.filter(call => call.status === "completed" && !completed.has(call.id));
      // Commit preceding text and its tool boundary in the same render, including on resubscription.
      const pendingText = pendingTextUpdatesRef.current.get(conversationId);
      pendingTextUpdatesRef.current.delete(conversationId);
      mapCachedMessages(queryClient, conversationId, (message) =>
        message.id === task.assistantMessageId ? { ...applyPendingText(message, pendingText), toolCalls: payload.calls } : message,
      );
      if (selectedIdRef.current === conversationId && previewBrowser.current.pathname === "/ai/chat") {
        for (const call of newCompletions) {
          if (call.name !== "web_preview" || !call.output) continue;
          try {
            const result = JSON.parse(call.output) as { status?: unknown; url?: unknown };
            if (result.status === "ready" && typeof result.url === "string" && webPreviewUrl(result.url)) {
              previewBrowser.current.openCompanionTab("browser", result.url);
              setCompanionView(view => view === "closed" ? "split" : view);
            }
          } catch {
            // An incomplete or historical tool receipt does not navigate the user.
          }
        }
      }
      if (newCompletions.some(call => call.name === "manage_mcp")) {
        void queryClient.invalidateQueries({ queryKey: ["mcp-plugins"] });
      }
      if (newCompletions.some(call => {
        if (call.name !== "skills") return false;
        try {
          const action: unknown = JSON.parse(call.arguments)?.request?.action;
          return action === "install" || action === "update" || action === "remove" || action === "reload";
        } catch {
          return false;
        }
      })) {
        void queryClient.invalidateQueries({ queryKey: ["ai", "settings-skills", "installed"] });
        void queryClient.invalidateQueries({ queryKey: ["ai-chat", "installed-skills"] });
      }
      return;
    }
    if (payload.type === "textDelta") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const assistantId = task.assistantMessageId;
      if (assistantId) {
        scheduleTextUpdate(conversationId, assistantId, payload.delta, payload.snapshot);
      }
      return;
    }
    if (payload.type === "contextTrimmed") {
      if (activeTasksRef.current[conversationId]?.taskId !== event.taskId) return;
      toast.info(`本次请求为适配上下文窗口，已裁剪较早的 ${payload.turns} 轮对话。`);
      return;
    }
    if (payload.type === "contextCompressed") {
      if (activeTasksRef.current[conversationId]?.taskId !== event.taskId) return;
      if (payload.automatic) {
        toast.info(`上下文接近模型上限，已自动压缩 ${payload.messages} 条较早消息。`);
      }
      return;
    }
    if (payload.type === "usage") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      const assistantId = task.assistantMessageId;
      if (!assistantId) return;
      mapCachedMessages(queryClient, conversationId, (message) =>
        message.id === assistantId ? { ...message, usage: payload.usage } : message,
      );
      return;
    }
    if (payload.type === "webSearchUpdate") {
      const task = activeTasksRef.current[conversationId];
      if (!task || task.taskId !== event.taskId) return;
      mapCachedMessages(queryClient, conversationId, (message) =>
        message.id === task.assistantMessageId
          ? { ...message, webSearch: payload.search }
          : message,
      );
      return;
    }
    if (payload.type === "modelImagesSaved") {
      const task = activeTasksRef.current[conversationId];
      if (task?.taskId !== event.taskId) return;
      mapCachedMessages(queryClient, conversationId, message =>
        message.id === task.assistantMessageId ? { ...message, attachments: payload.attachments } : message,
      );
      void queryClient.invalidateQueries({ queryKey: generatedImageHistoryQueryKey });
      return;
    }
    if (payload.type === "imageProgress") {
      if (activeTasksRef.current[conversationId]?.taskId !== event.taskId) return;
      upsertCachedMessage(queryClient, conversationId, payload.message);
      void queryClient.invalidateQueries({ queryKey: generatedImageHistoryQueryKey });
      return;
    }
    if (payload.type === "completed" || payload.type === "cancelled") {
      if (activeTasksRef.current[conversationId]?.taskId !== event.taskId) return;
      rememberFinishedTask(event.taskId);
      if (payload.type === "cancelled") agentMessageQueue.hold(conversationId);
      const wasRegeneration = regeneratingMessageIdsRef.current.delete(payload.message.id);
      pendingTextUpdatesRef.current.delete(conversationId);
      pendingStopConversationIdsRef.current.delete(conversationId);
      upsertCachedMessage(queryClient, conversationId, payload.message);
      setSessions((current) =>
        current.map((session) =>
          session.id === conversationId
            ? {
                ...session,
                updatedAt: payload.message.updatedAt,
              }
            : session,
        ),
      );
      delete pendingRef.current[conversationId];
      releaseActiveTask(conversationId);
      if (
        payload.message.generationKind === "imageGeneration" ||
        payload.message.attachments.some(attachment => attachment.kind === "image")
      ) {
        void queryClient.invalidateQueries({ queryKey: generatedImageHistoryQueryKey });
      }
      if (payload.type === "completed" && wasRegeneration) {
        toast.success("已重新生成");
      }
      return;
    }
    if (payload.type === "failed") {
      const failedTask = activeTasksRef.current[conversationId];
      if (failedTask?.taskId !== event.taskId) return;
      rememberFinishedTask(event.taskId);
      agentMessageQueue.hold(conversationId);
      flushPendingTextUpdates();
      pendingStopConversationIdsRef.current.delete(conversationId);
      if (!failedTask.agentExecution && payload.code !== "ai.cancelled") {
        shownFailures.current.add(event.taskId);
        if (shownFailures.current.size > 64) {
          const oldest = shownFailures.current.values().next().value;
          if (oldest) shownFailures.current.delete(oldest);
        }
        if (failedTask.generationKind === "chat") showAiTextGenerationFailureToast(payload);
        else toast.error(payload.message);
      }
      const failedAssistantId = failedTask.assistantMessageId;
      if (failedAssistantId) {
        regeneratingMessageIdsRef.current.delete(failedAssistantId);
      }
      mapCachedMessages(queryClient, conversationId, (message) =>
        message.id === failedAssistantId ? { ...message, status: "failed", agentFailureCode: payload.code,
          agentFailureMessage: payload.message, updatedAt: new Date().toISOString(),
          toolCalls: message.toolCalls.map((call) => call.status === "running" ? { ...call, status: "interrupted" } : call),
        } : message,
      );
      delete pendingRef.current[conversationId];
      releaseActiveTask(conversationId);
      return;
    }
    if (payload.type === "titleUpdated") {
      setSessions((current) =>
        current.map((session) =>
          session.id === conversationId && session.title === "新会话" ? { ...session, title: payload.title } : session,
        ),
      );
    }
  }, [
    flushPendingTextUpdates,
    markStarting,
    queryClient,
    rememberGenerationStart,
    releaseActiveTask,
    scheduleTextUpdate,
    streamSequence,
    rememberFinishedTask,
    settleCancelledTask,
  ]);

  useEffect(() => {
    let cancelled = false;
    void Promise.all([
      queryClient.fetchQuery(groupOptions),
      commandData(
        commands.listAiChatConversations({
          cursor: null,
          includeConversationId:
            selectedIdRef.current ?? useAiChatSidebarStore.getState().lastActiveConversationId,
          limit: conversationPageSize,
        }),
      ),
    ])
      .then(async ([nextGroups, conversationPage]) => {
        if (cancelled) return;
        const nextSessions = conversationPage.included
          ? [...conversationPage.items, conversationPage.included]
          : conversationPage.items;
        for (const task of conversationPage.activeTasks ?? []) {
          if (!stoppedTaskIdsRef.current.has(task.taskId)) activeTasksRef.current[task.conversationId] ??= task;
        }
        // During initial loading no new handoff or local dispatch can race
        // this check. Consult the host again only for a vanished predecessor.
        if (initial?.queue?.length) {
          const held = await checkRestoredQueue(initial.queue, activeTasksRef.current, async () => {
            if (!residency.owner) return [];
            return (await commandData(commands.readAiChatView(residency.owner)))?.recent ?? [];
          });
          if (cancelled) return;
          held.forEach(id => agentMessageQueue.hold(id));
        }
        setActiveTasks({ ...activeTasksRef.current });
        reconcileMessageCache(queryClient, queryClient.getQueryData(conversationPreviewKey), nextSessions);
        queryClient.setQueryData(conversationPreviewKey, nextSessions);
        setSessions(nextSessions);
        setConversationNextCursor(conversationPage.nextCursor);
        setConversationHasMore(conversationPage.hasMore);
        const current = selectedIdRef.current;
        const restored = current && nextSessions.some((session) => session.id === current)
          ? current
          : restoreConversationId(
              nextSessions,
              useAiChatSidebarStore.getState().lastActiveConversationId,
            );
        const restoredProjectId = nextSessions.find(session => session.id === restored)?.groupId;
        const project = nextGroups.find(group => group.id === restoredProjectId);
        if (!current && project && restoreProjectOnLoad(project, restored)) return;
        selectedIdRef.current = restored;
        setSelectedId(restored);
        setLastActiveConversationId(restored);
      })
      .catch((error) => {
        if (!cancelled) {
          for (const row of initial?.queue ?? []) agentMessageQueue.hold(row.conversationId);
          toast.error(errorMessage(error));
        }
      })
      .finally(() => {
        if (!cancelled) setLoadingConversations(false);
      });
    return () => {
      cancelled = true;
    };
  }, [queryClient, setLastActiveConversationId]);

  // Bind subscriptions to the turn as well as the conversation. A direct
  // start may replace the channel without changing the selected conversation.
  const subscriptionIds = visible || queuedMessages.length > 0 ? [...new Set([
    ...Object.keys(activeTasks),
    ...(visible && selectedId && messagesQuery.isSuccess ? [selectedId] : []),
  ])].sort().map(id => `${id}:${activeTasks[id]?.taskId ?? ""}`).join(",") : "";
  const replayReady = !!activeTask && messagesQuery.isSuccess && !messagesQuery.isFetching && modelsQuery.isSuccess;
  const consuming = visible || queuedMessages.length > 0;
  const consumingRef = useRef(consuming);
  const releaseDirect = useCallback((taskId: string, conversationId: string, channel: Channel<AiChatStreamEvent>) => {
    channel.onmessage = () => undefined;
    void commandData(commands.detachAiChatTask({ conversationId, taskId, channelId: channel.id })).catch(() => undefined);
  }, []);
  useLayoutEffect(() => {
    consumingRef.current = consuming;
    return () => {
      consumingRef.current = false;
      for (const [taskId, { conversationId, channel }] of directChannels.current) {
        releaseDirect(taskId, conversationId, channel);
      }
      directChannels.current.clear();
    };
  }, [consuming, releaseDirect]);
  useEffect(() => {
    if (!subscriptionIds) return;
    let disposed = false;
    const channels = subscriptionIds.split(",").map(key => {
      const conversationId = key.slice(0, key.indexOf(":"));
      const channel = new Channel<AiChatStreamEvent>();
      channel.onmessage = event => { if (!disposed) handleStreamEvent(event); };
      const previous = activeTasksRef.current[conversationId]?.taskId;
      const subscription = commandData(commands.subscribeAiChatTask({ conversationId }, channel));
      void subscription.then(task => directChannels.current.delete(task.taskId)).catch(async reason => {
        if (reason instanceof AppCommandError && reason.detail.code === "ai.chat_subscription_replaced") return;
        if (disposed || activeTasksRef.current[conversationId]?.taskId !== previous
          || (!previous && pendingRef.current[conversationId])) return;
        if (!previous && reason instanceof AppCommandError && reason.detail.code === "ai.chat_task_not_found") {
          const cached = queryClient.getQueryData<MessagePages>(messageQueryKey(conversationId));
          if (!cached?.pages.some(page => page.items.some(item => item.status === "streaming"))) return;
        }
        if (previous) {
          // A final event may have raced the subscription request. Inspect
          // only the exact assistant row, never assume that absence is success.
          if (agentMessageQueue.snapshot().some(item => item.conversationId === conversationId && item.status === "waiting")) {
            const expected = activeTasksRef.current[conversationId]?.assistantMessageId;
            const page = await commandData(commands.listAiChatMessages({
              conversationId, beforeSequence: null, limit: messagePageSize,
            })).catch(() => undefined);
            if (disposed || activeTasksRef.current[conversationId]?.taskId !== previous) return;
            if (!page?.items.some(message => message.id === expected && message.status === "completed")) {
              agentMessageQueue.hold(conversationId);
            }
          }
          rememberFinishedTask(previous);
          void queryClient.invalidateQueries({ queryKey: generatedImageHistoryQueryKey });
        }
        releaseActiveTask(conversationId);
        void queryClient.invalidateQueries({ queryKey: messageQueryKey(conversationId) });
      });
      return () => {
        channel.onmessage = () => undefined;
        void subscription.then(task => commandData(commands.detachAiChatTask({
          conversationId, taskId: task.taskId, channelId: channel.id,
        }))).catch(() => undefined);
      };
    });
    return () => {
      disposed = true;
      channels.forEach(detach => detach());
    };
  }, [subscriptionIds, subscriptionRevision, replayReady, handleStreamEvent, queryClient, releaseActiveTask, rememberFinishedTask]);

  const clearDraftAttachments = useCallback((removeRemote: boolean) => {
    const current = attachmentsRef.current;
    for (const attachment of current) {
      discardedDraftsRef.current.add(attachment.localId);
      if (attachment.previewUrl) URL.revokeObjectURL(attachment.previewUrl);
      if (removeRemote && attachment.remote) {
        void commandData(
          commands.removeAiChatAttachment({ attachmentId: attachment.remote.id }),
        ).catch(() => undefined);
      }
    }
    attachmentsRef.current = [];
    setAttachments([]);
  }, []);

  const createSession = useCallback(async (
    groupId: string | null,
    projectOpenIntent?: number,
    branch?: BranchAiChatRequest,
  ): Promise<AiChatConversation | null> => {
    const pending = creatingSessionRef.current;
    if (pending && pending.groupId === groupId && projectOpenIntent === undefined) return null;
    const intent = projectOpenIntent ?? ++projectIntent.current;
    if (pending) {
      await pending.finished;
      if (intent !== projectIntent.current) return null;
    }
    let finishCreation!: () => void;
    const finished = new Promise<void>(resolve => { finishCreation = resolve; });
    creatingSessionRef.current = { groupId, finished };
    setCreatingSession(true);
    try {
      const session = await commandData(
        commands.createAiChatConversation(branch ?? {
          agentMode: true,
          title: null,
          groupId,
          modelConfigId:
            chatModels.find((candidate) => candidate.isDefault)?.id ?? chatModels[0]?.id ?? null,
        }),
      );
      if (selectedIdRef.current === session.id) return session;
      if (!branch && !session.messageCount) {
        queryClient.setQueryData<MessagePages>(messageQueryKey(session.id), current => current ?? emptyMessagePages());
      }
      setSessions((current) => [session, ...current.filter(item => item.id !== session.id)]);
      if (projectIntent.current !== intent) return null;
      clearDraftAttachments(true);
      if (!selectedIdRef.current && draftKnowledge && !branch) saveKnowledge(session.id, draftKnowledge);
      setDraftKnowledge(undefined);
      selectedIdRef.current = session.id;
      setSelectedId(session.id);
      setLastActiveConversationId(session.id, session.groupId ?? ungroupedContainerId);
      setInput("");
      return session;
    } catch (error) {
      if (intent === projectIntent.current) toast.error(errorMessage(error));
      return null;
    } finally {
      finishCreation();
      creatingSessionRef.current = null;
      setCreatingSession(false);
    }
  }, [chatModels, clearDraftAttachments, draftKnowledge, queryClient, saveKnowledge, setLastActiveConversationId]);

  const selectSession = (conversation: AiChatConversation, knownProject?: AiChatGroup) => {
    projectIntent.current++;
    const targetProject = knownProject ?? groups.find(group => group.id === conversation.groupId);
    if (targetProject) void projectEntry.enter(targetProject.id, conversation.id, !knownProject && conversation.id !== selectedIdRef.current).catch(() => undefined);
    else projectEntry.leave();
    const conversationId = conversation.id;
    if (conversationId === selectedIdRef.current) return;
    clearDraftAttachments(true);
    setDraftKnowledge(undefined);
    setSessions((current) =>
      current.some((session) => session.id === conversationId)
        ? current
        : [conversation, ...current],
    );
    selectedIdRef.current = conversationId;
    setSelectedId(conversationId);
    setLastActiveConversationId(conversationId, conversation.groupId ?? ungroupedContainerId);
  };

  const showConversationWorkspace = () => {
    setTeamView("projects");
    setWorkspaceView("conversation");
    revealPrimaryOnSplit.current = companionExpanded;
    setCompanionView((view) => view === "expanded" ? "split" : view);
    if (chatViewportRef.current) chatViewportRef.current.scrollLeft = 0;
  };

  const openedTrayRequest = useRef<string | null>(null);
  const openTrayChat = useEffectEvent(async () => {
    showConversationWorkspace();
    const session = await createSession(null);
    if (session && selectedIdRef.current === session.id) {
      composerTextareaRefs.current.primary?.focus();
    }
  });
  useEffect(() => {
    if (pathname !== "/ai/chat" || loadingConversations || search !== "?trayNew=1") return;
    if (openedTrayRequest.current === locationKey || !claimTrayNewChat(routeState)) return;
    openedTrayRequest.current = locationKey;
    void openTrayChat().finally(() => settleTrayRoute(locationKey));
  }, [pathname, search, locationKey, routeState, loadingConversations]);

  const revealTeamNotification = useEffectEvent(() => {
    setWorkspaceView("conversation");
    setTeamView("rooms");
  });
  useEffect(() => {
    if (pathname === "/ai/chat" && isPendingTrayRoute(routeState, locationKey)
        && new URLSearchParams(search).has(notificationTeamParam)) revealTeamNotification();
  }, [pathname, search, locationKey, routeState]);

  const revealNotificationConversation = useEffectEvent((conversation: AiChatConversation) => {
    selectSession(conversation);
    showConversationWorkspace();
  });
  useEffect(() => {
    if (pathname !== "/ai/chat" || loadingConversations) return;
    const conversationId = new URLSearchParams(search).get(notificationConversationParam);
    if (!conversationId) return;
    let disposed = false;
    void commandData(commands.listAiChatConversations({ cursor: null, includeConversationId: conversationId, limit: 1 }))
      .then(page => {
        if (disposed) return;
        const conversation = [...page.items, page.included].find(item => item?.id === conversationId);
        if (conversation) revealNotificationConversation(conversation);
        else toast.info("该会话已删除或无法读取。");
      })
      .catch(error => { if (!disposed) toast.error(errorMessage(error)); })
      .finally(() => { if (!disposed) settleTrayRoute(locationKey); });
    return () => { disposed = true; };
  }, [pathname, search, locationKey, loadingConversations]);

  const branchSession = async (source: AiChatConversation, throughMessageId: string | null) => {
    const branch = await createSession(source.groupId, undefined, {
      sourceConversationId: source.id, throughMessageId,
    });
    if (!branch || !mountedRef.current || selectedIdRef.current !== branch.id) return;
    if (branch.groupId) {
      void projectEntry.enter(branch.groupId, branch.id, true).catch(reportSidebarError);
      useAiChatSidebarStore.getState().setGroupExpanded(branch.groupId, true);
    } else {
      projectEntry.leave();
    }
    setActiveCommandId(null);
    setTranslationMode(false);
    setPromptPickerOpen(false);
    showConversationWorkspace();
  };

  const openProject = async (project: AiChatGroup, preferred = useAiChatSidebarStore.getState().lastProjectConversations[project.id] ?? null) => {
    const intent = ++projectIntent.current;
    try {
      const entry = await projectEntry.enter(project.id, preferred, true);
      if (!entry || intent !== projectIntent.current) return;
      showConversationWorkspace();
      if (entry.resume) selectSession(entry.resume, project);
      else await createSession(project.id, intent);
    } catch (error) {
      if (intent === projectIntent.current) toast.error(errorMessage(error));
    }
  };
  const changeAgentScope = async (value: string) => {
    try {
      const intent = ++projectIntent.current;
      if (value === "machine") {
        const preferred = useAiChatSidebarStore.getState().lastProjectConversations[ungroupedContainerId];
        let recent = sessions.find(session => session.id === preferred && !session.groupId);
        if (preferred && !recent) {
          const page = await commandData(commands.listAiChatConversations({cursor: null, includeConversationId: preferred, limit: 1}));
          recent = [...page.items, page.included].find(session => session?.id === preferred && !session.groupId) ?? undefined;
        }
        if (intent !== projectIntent.current) return;
        recent ??= sessions.find(session => !session.groupId);
        if (recent) selectSession(recent);
        else await createSession(null, intent);
        return;
      }
      if (value === "pick" || value === "clear-directory") {
        if (!selected) return;
        const updated = await commandData(commands.setAiChatWorkDirectory(selected.id, value === "clear-directory"));
        replaceConversation(updated);
        return;
      }
      const project = groups.find(group => group.id === value);
      if (!project) return;
      await openProject(project);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  };
  const restoreProjectOnLoad = useEffectEvent((project: AiChatGroup, preferred: string | null) => {
    if (!drawingChat || initial) return false;
    void openProject(project, preferred);
    return true;
  });

  const renameSession = async (session: AiChatConversation, title: string) => {
    replaceConversation(
      await commandData(commands.renameAiChatConversation({ conversationId: session.id, title })),
    );
    void refreshConversations().catch((error) => toast.error(errorMessage(error)));
  };

  const deleteSession = async (session: AiChatConversation) => {
    await commandData(commands.deleteAiChatConversation({ conversationId: session.id }));
    discardStoppedStart(stoppedStarts, session.id);
    delete pendingRef.current[session.id];
    pendingStopConversationIdsRef.current.delete(session.id);
    agentMessageQueue.clear(session.id);
    setThoughts(current => Object.fromEntries(Object.entries(current)
      .filter(([, thought]) => thought.conversationId !== session.id)));
    queryClient.removeQueries({ queryKey: messageQueryKey(session.id), exact: true });
    void queryClient.invalidateQueries({ queryKey: generatedImageHistoryQueryKey });
    removeConversationMetadata(session.id);
    const remaining = sessions.filter((item) => item.id !== session.id);
    setSessions((current) => current.filter((item) => item.id !== session.id));
    if (selectedIdRef.current === session.id) {
      const fallback = restoreConversationId(remaining, null);
      selectedIdRef.current = fallback;
      setSelectedId(fallback);
      setLastActiveConversationId(fallback);
    }
  };

  const createGroup = async (request: CreateAiChatGroupRequest): Promise<AiChatGroup> => {
    const created = await commandData(commands.createAiChatGroup(request));
    setGroups((current) => request.existingGroupId
      ? current.map((group) => group.id === created.id ? created : group)
      : [...current, created]);
    return created;
  };

  const renameGroup = async (group: AiChatGroup, name: string) => {
    const updated = await commandData(commands.renameAiChatGroup({ groupId: group.id, name }));
    setGroups((current) => current.map((item) => (item.id === updated.id ? updated : item)));
  };

  const deleteGroup = async (group: AiChatGroup) => {
    await commandData(commands.deleteAiChatGroup({ groupId: group.id }));
    setGroups((current) => current.filter((item) => item.id !== group.id));
    setSessions((current) =>
      current.map((session) =>
        session.groupId === group.id ? { ...session, groupId: null } : session,
      ),
    );
  };

  const setPinned = async (
    session: AiChatConversation,
    isPinned: boolean,
  ): Promise<AiChatConversation> => {
    const updated = await commandData(
      commands.setAiChatConversationPinned({ conversationId: session.id, isPinned }),
    );
    replaceConversation(updated);
    void refreshConversations().catch((error) => toast.error(errorMessage(error)));
    return updated;
  };

  const moveSession = async (
    session: AiChatConversation,
    groupId: string | null,
  ): Promise<AiChatConversation> => {
    const updated = await commandData(
      commands.moveAiChatConversation({ conversationId: session.id, groupId }),
    );
    replaceConversation(updated);
    void refreshConversations().catch((error) => toast.error(errorMessage(error)));
    return updated;
  };

  const reportSidebarError = useCallback((error: unknown) => {
    toast.error(errorMessage(error));
  }, []);

  const selectModel = async (modelId: string) => {
    if (!selected || selectingChatModelRef.current) return;
    setModelMenuSurface(null);
    if (selected.modelConfigId === modelId) return;
    selectingChatModelRef.current = true;
    setSelectingChatModel(true);
    try {
      replaceConversation(
        await commandData(
          commands.setAiChatConversationModel({
            conversationId: selected.id,
            modelConfigId: modelId,
          }),
        ),
      );
      void refreshConversations().catch((error) => toast.error(errorMessage(error)));
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      selectingChatModelRef.current = false;
      setSelectingChatModel(false);
    }
  };

  const uploadFiles = async (source: DroppedFiles) => {
    if (isGenerating || isUploading || translating) return;
    if (translationMode || activeCommand?.id === "contextCompression") {
      toast.warning(translationMode ? "翻译仅支持输入文本。" : "压缩上下文时不能附带文件。");
      return;
    }
    if (reviewScope !== null && (typeof source === "function" || source.length > 0)) {
      toast.warning("请在输入框中指定审查范围。");
      return;
    }
    let target = selected;
    if (!target) target = await createSession(null);
    if (!target) return;
    const accepted = attachmentsRef.current.map(item => item.file);
    setPreparing(true);
    try {
      const files = typeof source === "function" ? [await source()] : source;
      for (const file of files) {
        if (!mountedRef.current || selectedIdRef.current !== target.id) return;
        const mediaType = inferAttachmentMediaType(file.name, file.type);
        const mediaKind = attachmentMediaKind(file.name, file.type);
        const { warning } = usageFor([...accepted, file]);
        if (warning) {
          toast.warning(warning);
          continue;
        }
        accepted.push(file);
        const videoUpload = attachmentVideoType(file.name) ? fileBase64(file) : undefined;
        const draft: DraftAttachment = {
          videoUpload,
          localId: crypto.randomUUID(),
          file,
          previewUrl: mediaKind === "image" ? URL.createObjectURL(file) : null,
          remote: null,
          uploading: true,
        };
        discardedDraftsRef.current.delete(draft.localId);
        setAttachments((current) => [...current, draft]);
        try {
          const remote = await commandData(
            commands.uploadAiChatAttachment({
              conversationId: target.id,
              fileName: file.name,
              mediaType,
              dataBase64: await (videoUpload ?? fileBase64(file)),
            }),
          );
          if (
            !mountedRef.current ||
            discardedDraftsRef.current.has(draft.localId) ||
            selectedIdRef.current !== target.id
          ) {
            await commandData(
              commands.removeAiChatAttachment({ attachmentId: remote.id }),
            ).catch(() => undefined);
            if (mountedRef.current) {
              setAttachments((current) =>
                current.filter((item) => item.localId !== draft.localId),
              );
            }
            continue;
          }
          setAttachments((current) =>
            current.map((item) =>
              item.localId === draft.localId ? { ...item, remote, uploading: false, videoUpload: undefined } : item,
            ),
          );
        } catch (error) {
          accepted.pop();
          if (draft.previewUrl) URL.revokeObjectURL(draft.previewUrl);
          setAttachments((current) => current.filter((item) => item.localId !== draft.localId));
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
    await uploadFiles(files);
  };

  const pasteAttachments = async (event: ClipboardEvent<HTMLTextAreaElement>) => {
    if (
      activeCommand?.allowsAttachments === false || translationMode ||
      reviewScope !== null ||
      isGenerating ||
      translating ||
      isUploading
    ) {
      return;
    }
    const files = pastedAttachmentFiles(event.clipboardData);
    if (files.length === 0) return;
    event.preventDefault();
    await uploadFiles(files);
  };

  const removeAttachment = async (attachment: DraftAttachment) => {
    try {
      if (attachment.remote) {
        await commandData(
          commands.removeAiChatAttachment({ attachmentId: attachment.remote.id }),
        );
      }
      if (attachment.previewUrl) URL.revokeObjectURL(attachment.previewUrl);
      setAttachments((current) => current.filter((item) => item.localId !== attachment.localId));
    } catch (error) {
      toast.error(errorMessage(error));
    }
  };

  const clearAttachments = async () => {
    if (isUploading) return;
    setPreparing(true);
    try {
      for (const item of attachments) await removeAttachment(item);
    } finally {
      if (mountedRef.current) setPreparing(false);
    }
  };

  const copyMessage = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedMessageId(id);
      if (copyResetTimerRef.current) clearTimeout(copyResetTimerRef.current);
      copyResetTimerRef.current = setTimeout(() => {
        setCopiedMessageId(null);
        copyResetTimerRef.current = null;
      }, 1_500);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  };

  const regenerateMessage = async (message: AiChatMessage, prompt?: AiChatMessage) => {
    if (message.generationKind === "translation") {
      if (
        !selected ||
        isGenerating ||
        translating ||
        message.role !== "assistant"
      ) return;
      const settings = translationSettingsQuery.data;
      const config = resolveTranslationRegenerationConfig(
        eligibleTranslationProviderConfigs,
        translationProvider,
        translationTargetLanguage,
        settings?.defaultProvider ?? null,
        settings?.defaultTargetLanguage ?? "",
      );
      if (!config) {
        toast.warning("没有可用的翻译供应商，请先完成配置、测试并启用供应商。");
        return;
      }
      setTranslating(true);
      setRegeneratingTranslationMessageId(message.id);
      try {
        const updated = await commandData(
          commands.regenerateAiChatTranslation({
            conversationId: selected.id,
            assistantMessageId: message.id,
            provider: config.provider,
            targetLanguage: config.targetLanguage,
          }),
        );
        upsertCachedMessage(queryClient, selected.id, updated);
        setSessions((current) =>
          current.map((session) =>
            session.id === selected.id
              ? { ...session, updatedAt: updated.updatedAt }
              : session,
          ),
        );
        toast.success("已重新生成");
      } catch (error) {
        toast.error(errorMessage(error));
      } finally {
        setTranslating(false);
        setRegeneratingTranslationMessageId(null);
      }
      return;
    }
    const generationKind = message.generationKind;
    if (
      !selected ||
      isGenerating ||
      message.role !== "assistant" ||
      (generationKind === "chat" ? !model : !imageModel)
    ) return;
    if (pendingRef.current[selected.id] || activeTasksRef.current[selected.id]) return;
    const previousKnowledge = knowledgeSelectionOf(message);
    try {
      await startMessage({
        conversationId: selected.id,
        ...(previousKnowledge && { knowledge: previousKnowledge }),
        content: "",
        attachmentIds: [],
        regenerateAssistantMessageId: message.id,
        modelConfigId: generationKind === "imageGeneration" ? imageModel?.id ?? null : null,
        webSearchEnabled: generationKind === "chat" && message.webSearch !== null,
        ...(generationKind === "chat" && message.webSearch?.options ? { webSearchOptions: message.webSearch.options } : {}),
        generationKind,
        contextCompression: false,
        mcpPluginIds: generationKind === "chat" && !message.webSearch ? selectedMcpPluginIds : [],
        commandPermission,
        extraBodySelections: generationKind === "chat"
          ? buildExtraBodySelections(extraBodyControls, extraBodySelectionState)
          : buildExtraBodySelections(imageExtraControls, imageSelectionState),
        imageGenerationOptions: generationKind === "imageGeneration"
          ? imageGenerationOptions
          : null,
      }, [], isAgentChatReply(message, prompt, remoteProject), message);
    } catch (error) {
      if (isCancellationError(error)) return;
      if (generationKind === "chat") showStartFailure(error);
      else toast.error(errorMessage(error));
    }
  };

  const selectTranslationMode = () => {
    const settings = translationSettingsQuery.data;
    const preferred = eligibleTranslationProviderConfigs.find(
      (provider) => provider.provider === settings?.defaultProvider,
    ) ?? eligibleTranslationProviderConfigs[0] ?? null;
    const preferredTarget = preferred?.capabilities.targetLanguages.find(
      (language) => language.code === settings?.defaultTargetLanguage,
    )?.code ?? preferred?.capabilities.targetLanguages[0]?.code ?? "";
    setActiveCommandId(null);
    setCommandMenuDismissed(true);
    setSelectedCommandId(null);
    setTranslationMode(true);
    setTranslationProvider(preferred?.provider ?? null);
    setTranslationTargetLanguage(preferredTarget);
    if (eligibleTranslationProviderConfigs.length === 0) {
      toast.warning("请先在设置 > AI > 翻译配置中启用一个测试成功的供应商。");
    }
  };

  const selectComposerCommand = (command: ComposerCommandDefinition) => {
    if (command.id === "mcp") {
      setActiveCommandId(null);
      setTranslationMode(false);
      setCommandMenuDismissed(true);
      setSelectedCommandId(null);
      setInput("");
      setPromptPickerOpen(false);
      setMcpPickerOpen(true);
      return;
    }
    setMcpPickerOpen(false);
    if (command.id === "promptLibrary") {
      setActiveCommandId(null);
      setTranslationMode(false);
      setCommandMenuDismissed(true);
      setSelectedCommandId(null);
      setInput("");
      setPromptPickerOpen(true);
      return;
    }
    setPromptPickerOpen(false);
    if (command.id === "translation") {
      selectTranslationMode();
      setInput("");
      return;
    }
    setTranslationMode(false);
    if (command.id === "securityReview" || command.id === "planMode") {
      pendingComposerFocusRef.current = activeComposerSurface;
    }
    setActiveCommandId(command.id);
    setCommandMenuDismissed(false);
    setSelectedCommandId(null);
    setInput("");
  };

  const selectPrompt = (prompt: PromptEntry) => {
    setActiveCommandId(null);
    setTranslationMode(false);
    setCommandMenuDismissed(true);
    setPromptPickerOpen(false);
    pendingComposerFocusRef.current = activeComposerSurface;
    setInput(prompt.content);
  };

  const selectSkill = (id: string) => {
    setCommandMenuDismissed(true);
    setSelectedSkillId(null);
    setInput("$" + id + " ");
    pendingComposerFocusRef.current = activeComposerSurface;
  };

  const composerPreferences = useComposerPreferences(selectedMessages,
    drawingChat && !companionExpanded && !!model && !!selected
    && !input && !isGenerating && !translating && !translationMode && !activeCommand
    && !attachments.length && !commandMenuOpen && !skillMenuOpen && !promptPickerOpen && !mcpPickerOpen,
    setInput, model?.id, selected?.id ?? null);

  const handleComposerKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || composerPreferences.handleSuggestion(event)) return;
    if (skillMenuOpen) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        if (highlightedSkill) {
          const index = skillMatches.indexOf(highlightedSkill);
          const direction = event.key === "ArrowDown" ? 1 : -1;
          setSelectedSkillId(skillMatches[(index + direction + skillMatches.length) % skillMatches.length]?.id ?? null);
        }
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setCommandMenuDismissed(true);
        return;
      }
      if (event.key === "Enter" && !event.shiftKey && (highlightedSkill || skillQuery === "")) {
        event.preventDefault();
        if (highlightedSkill) selectSkill(highlightedSkill.id);
        return;
      }
    }
    if (commandMenuOpen) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        if (commandMatches.length === 0) return;
        const currentIndex = commandMatches.findIndex(
          (command) => command.id === selectedCommandId,
        );
        const direction = event.key === "ArrowDown" ? 1 : -1;
        const startingIndex = currentIndex >= 0
          ? currentIndex
          : direction > 0
            ? -1
            : 0;
        const nextIndex =
          (startingIndex + direction + commandMatches.length) % commandMatches.length;
        setSelectedCommandId(commandMatches[nextIndex]?.id ?? null);
        return;
      }
      if (event.key === "Enter") {
        const command = commandMatches.find((item) => item.id === selectedCommandId);
        if (command) {
          event.preventDefault();
          selectComposerCommand(command);
        }
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setCommandMenuDismissed(true);
        return;
      }
    }
    if (skill && event.key === "Backspace" && event.currentTarget.selectionStart === 0 && event.currentTarget.selectionEnd === 0) {
      event.preventDefault();
      setInput(input.slice(skill.length));
      return;
    }
    if ((activeCommand || translationMode) && !input && event.key === "Backspace") {
      event.preventDefault();
      setActiveCommandId(null);
      setTranslationMode(false);
      return;
    }
    if (isSendKey(event, composerPreferences.sendKey) && canUseCommands) {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
    }
  };

  const pauseInterruptedStart = async (pending: PendingMessage, task?: AiChatTask) => {
    const { request, attachments, previousMessageId, stopping } = pending;
    const { conversationId } = request;
    const page = await latestMessages(conversationId).catch(() => null);
    if (!mountedRef.current || pendingRef.current[conversationId] !== pending
      || (!stopping && (pending.started || pending.stopping))) return;
    if (pending.original) {
      const original = pending.original;
      const saved = page?.items.find(message => message.id === original.id);
      if (saved) upsertCachedMessage(queryClient, conversationId, saved);
      if (!saved || (saved.status === "completed" && saved.updatedAt === original.updatedAt && saved.content === original.content)) {
        stoppedStarts.set(conversationId, { state: "continue" });
      }
      settleCancelledTask(conversationId, task?.taskId, original.id);
      return;
    }
    const state = stoppedStartState(previousMessageId, page, task?.assistantMessageId);
    if (state !== "saved") {
      stoppedStarts.set(conversationId, { request, attachments, previousMessageId, state, assistantMessageId: task?.assistantMessageId });
    } else if (page) {
      appendCachedMessages(queryClient, conversationId, page.items);
    }
    settleCancelledTask(conversationId, task?.taskId, task?.assistantMessageId);
  };

  const startMessage = async (request: StartAiChatGenerationRequest, attachments: AiChatAttachment[], agentExecution: boolean, original?: AiChatMessage) => {
    const { conversationId } = request;
    const stopped = stoppedStarts.get(conversationId);
    const replay = stopped?.state !== "continue" && stopped?.request === request;
    if (replay) {
      stoppedStarts.delete(conversationId);
      const preferences = useAgentPreferences.getState();
      request = {
        ...request,
        commandPermission: request.commandPermission === "fullAccess" ? preferences.commandPermission : "askApproval",
        mcpPluginIds: request.mcpPluginIds?.filter(id => preferences.mcpPluginIds.includes(id)) ?? [],
      };
    } else {
      discardStoppedStart(stoppedStarts, conversationId);
    }
    pendingStopConversationIdsRef.current.delete(conversationId);
    const channel = new Channel<AiChatStreamEvent>();
    const cached = queryClient.getQueryData<MessagePages>(messageQueryKey(conversationId));
    const pending: PendingMessage = {
      startedAt: Date.now(), request, attachments, agentExecution, original,
      previousMessageId: cached?.pages.at(-1)?.items.at(-1)?.id,
    };
    channel.onmessage = event => {
      if (pendingRef.current[conversationId] === pending || event.payload.type === "titleUpdated") handleStreamEvent(event);
    };
    pendingRef.current[conversationId] = pending;
    markStarting(conversationId, true);
    let task: AiChatTask | null;
    let directChannel = channel;
    try {
      pending.start = commandData(commands.startAiChatGeneration(request, channel));
      task = await pending.start;
    } catch (error) {
      if (pending.stopping || pending.started || pendingRef.current[conversationId] !== pending) return;
      const code = error instanceof AppCommandError ? error.detail.code : undefined;
      if (agentExecution && isAgentStartInterruption(code)) {
        // A missing IPC response does not tell us whether the host started the turn.
        const subscription = new Channel<AiChatStreamEvent>();
        directChannel = subscription;
        subscription.onmessage = channel.onmessage;
        task = await commandData(commands.subscribeAiChatTask({ conversationId }, subscription)).catch(() => null);
        if (pending.stopping || pending.started || pendingRef.current[conversationId] !== pending) return;
        if (!task) return pauseInterruptedStart(pending);
      } else {
        agentMessageQueue.hold(conversationId);
        if (replay) stoppedStarts.set(conversationId, stopped);
        delete pendingRef.current[conversationId];
        markStarting(conversationId, false);
        throw error;
      }
    }
    if (!consumingRef.current || !mountedRef.current) releaseDirect(task.taskId, conversationId, directChannel);
    else if (!stoppedTaskIdsRef.current.has(task.taskId)) {
      directChannels.current.set(task.taskId, { conversationId, channel: directChannel });
    }
    if (pendingRef.current[conversationId] === pending && !stoppedTaskIdsRef.current.has(task.taskId)
      && !activeTasksRef.current[conversationId]) {
      activeTasksRef.current[conversationId] = task;
      setActiveTasks(current => ({ ...current, [conversationId]: task }));
    }
  };

  const refreshSteeredMessages = async (conversationId: string, steeringId: string) => {
    try {
      const page = await latestMessages(conversationId);
      if (!page.items.some(message => message.id === steeringId)) {
        // Later compression records can push the inserted message into an earlier page.
        await queryClient.invalidateQueries({ queryKey: messageQueryKey(conversationId) });
        return;
      }
      queryClient.setQueryData<MessagePages>(messageQueryKey(conversationId), current => {
        if (!current) return { pages: [page], pageParams: [null] };
        const updated = new Map(page.items.map(message => [message.id, message]));
        const pages = current.pages.map(slice => ({ ...slice, items: slice.items.map(message => {
          const stored = updated.get(message.id);
          if (!stored) return message;
          updated.delete(message.id);
          return { ...message, sequence: stored.sequence, createdAt: stored.createdAt,
            isSteering: stored.isSteering ?? false, steeringPositions: stored.steeringPositions ?? [] };
        }) }));
        const last = pages.at(-1);
        if (last) last.items = [...last.items, ...updated.values()].sort((a, b) => a.sequence - b.sequence);
        return { ...current, pages };
      });
      const latest = page.items.at(-1);
      if (latest) setSessions(current => current.map(session => session.id === conversationId
        ? { ...session, messageCount: Math.max(session.messageCount, latest.sequence + 1) } : session));
    } catch {
      void queryClient.invalidateQueries({ queryKey: messageQueryKey(conversationId) });
    }
  };

  const translateMessage = async (
    conversationId: string, content: string, provider: TranslationProviderKind, targetLanguage: string, queued = false,
  ) => {
    setTranslating(true);
    let userMessageStored = false;
    try {
      await appendTranslationExchange(
        {
          appendMessage: (request) => commandData(commands.appendAiChatMessage(request)),
          translateText: (request) => commandData(commands.translateText(request)),
        },
        {
          conversationId,
          provider,
          targetLanguage,
          text: content,
        },
        (message) => {
          if (message.role === "user") {
            userMessageStored = true;
            discardStoppedStart(stoppedStarts, conversationId);
          }
          appendCachedMessages(queryClient, conversationId, [message]);
          setSessions((current) =>
            current.map((session) =>
              session.id === conversationId
                ? {
                    ...session,
                    messageCount: Math.max(session.messageCount, message.sequence + 1),
                    updatedAt: message.updatedAt,
                  }
                : session,
            ),
          );
        },
      );
    } catch (error) {
      if (!userMessageStored) {
        if (queued) throw error;
        setInput(content);
      }
      toast.error(errorMessage(error));
    } finally {
      setTranslating(false);
    }
  };

  const dispatchQueue = useEffectEvent(async (conversationId: string) => {
    const task = activeTasksRef.current[conversationId];
    if ((!task && (pendingRef.current[conversationId] || startingIds.has(conversationId))) ||
        (task && (!task.agentExecution || task.status !== "running"))) return;
    const item = agentMessageQueue.claim(conversationId, task ? task.modelConfigId ?? null : undefined);
    if (!item) return;
    try {
      if (task) {
        await commandData(commands.controlAiAgentTask({
          conversationId, taskId: task.taskId, action: { steer: { id: item.id, content: item.content } },
        }));
        // Refresh the accepted user row and its new sequence while retaining the live assistant stream.
        await refreshSteeredMessages(conversationId, item.id);
      } else if (item.command?.kind === "translation") {
        await translateMessage(conversationId, item.content, item.command.provider, item.command.targetLanguage, true);
      } else {
        const groupId = sessions.find(session => session.id === conversationId)?.groupId;
        const remote = groups.some(group => group.id === groupId && group.remoteProjectDirectory);
        const agent = !item.command || (!!item.command.options.webSearchEnabled && isAgentWebSearch(item.content, remote));
        await startMessage({
          conversationId, content: item.content, regenerateAssistantMessageId: null, attachmentIds: [],
          modelConfigId: item.modelConfigId,
          generationKind: "chat", mcpPluginIds: item.mcpPluginIds, extraBodySelections: item.extraBodySelections,
          commandPermission: item.commandPermission ?? "askApproval",
          ...(item.knowledge && { knowledge: item.knowledge }),
          ...item.command?.options,
        }, [], agent);
      }
      agentMessageQueue.remove(item.id);
    } catch (error) {
      if (task && error instanceof AppCommandError &&
        ["ai.agent_steering_closed", "ai.agent_steering_limit", "ai.chat_task_not_found", "ai.agent_task_mismatch"].includes(error.detail.code)) {
        agentMessageQueue.update(item.id, { immediate: false, status: "waiting" });
      } else {
        agentMessageQueue.update(item.id, { status: "held", immediate: false });
        if (!isCancellationError(error)) {
          if (task) toast.error("补充消息发送失败，已保留在队列", { description: errorMessage(error) });
          else showStartFailure(error);
        }
      }
    }
  });

  useEffect(() => {
    if (loadingConversations) return;
    for (const id of new Set(queuedMessages.map(item => item.conversationId))) void dispatchQueue(id);
  }, [queuedMessages, activeTasks, startingIds, loadingConversations]);

  const send = async (
    event?: { preventDefault?: () => void },
    override?: { forceContextCompression?: boolean; continueTask?: boolean },
  ) => {
    event?.preventDefault?.();
    if (selectingChatModelRef.current) return;
    const continuing = override?.continueTask === true;
    if (continuing && (!canContinue || !selected || selectedIdRef.current !== selected.id
      || pendingRef.current[selected.id] || activeTasksRef.current[selected.id])) return;
    if (continuing && selected && stoppedStart && stoppedStart.state !== "continue") {
      if (stoppedStart.state === "checking" || stoppedStarts.get(selected.id) !== stoppedStart) return;
      if (stoppedStart.state === "unverified") {
        stoppedStart.state = "checking";
        const page = await latestMessages(selected.id).catch(() => null);
        const state = stoppedStartState(stoppedStart.previousMessageId, page, stoppedStart.assistantMessageId);
        stoppedStart.state = state === "saved" ? "unverified" : state;
        if (!page || state === "unverified" || !mountedRef.current || selectedIdRef.current !== selected.id
          || stoppedStarts.get(selected.id) !== stoppedStart) return;
        if (state === "saved") {
          stoppedStarts.delete(selected.id);
          appendCachedMessages(queryClient, selected.id, page.items);
          if (!isInterruptedAgentReply(page.items.at(-1), page.items.at(-2), remoteProject)) return;
        }
      }
      if (stoppedStart.state === "unwritten") {
        keepConversationAtBottomAfterSend(conversationScrollContextRef.current);
        await startMessage(stoppedStart.request, stoppedStart.attachments, true).catch(showStartFailure);
        return;
      }
    }
    if (!continuing && selected && !standaloneCommand && (runningAgent || (selectedQueue.length && !isGenerating && !attachments.length))
      && !override?.forceContextCompression) {
      if (!input.trim() || isUploading || attachments.length) return;
      try {
        agentMessageQueue.add({
          conversationId: selected.id, content: input, immediate: steerOnSubmit,
          ...(knowledge && { knowledge }),
          modelConfigId: queuedModelId, commandPermission,
          mcpPluginIds: [...selectedMcpPluginIds],
          extraBodySelections: buildExtraBodySelections(extraBodyControls, extraBodySelectionState),
        });
        setInput("");
      } catch (error) { toast.error(errorMessage(error)); }
      return;
    }
    if (!canUseCommands || (runningAgent && (override?.forceContextCompression || attachments.length || isUploading))) return;
    const forcedCompression = override?.forceContextCompression === true;
    if (translationMode && !forcedCompression) {
      if (attachments.length) {
        toast.warning("翻译仅支持输入文本，请先移除附件。");
        return;
      }
      if (!selected) {
        void createSession(null);
        toast.warning("正在创建会话，请稍后再次翻译。");
        return;
      }
      const provider = eligibleTranslationProviderConfigs.find(
        (candidate) => candidate.provider === translationProvider,
      );
      const content = input.trim();
      if (!provider) {
        toast.warning("没有可用的翻译供应商，请先完成配置、测试并启用供应商。");
        return;
      }
      if (!translationTargetLanguage) {
        toast.warning("请选择目标语言。");
        return;
      }
      if (!content) return;
      if ([...content].length > provider.capabilities.maxTextLength) {
        toast.warning(
          `原文超过${translationProviderLabel(provider.provider)}的单次最大长度 ${provider.capabilities.maxTextLength} 个字符。`,
        );
        return;
      }
      if (runningAgent) {
        try {
          agentMessageQueue.add({
            conversationId: selected.id, content, immediate: false, modelConfigId: null,
            mcpPluginIds: [], extraBodySelections: [],
            command: { kind: "translation", provider: provider.provider, targetLanguage: translationTargetLanguage },
          });
          setInput("");
        } catch (error) { toast.error(errorMessage(error)); }
      } else {
        setInput("");
        keepConversationAtBottomAfterSend(conversationScrollContextRef.current);
        await translateMessage(selected.id, content, provider.provider, translationTargetLanguage);
      }
      return;
    }
    if (!selected || isUploading) {
      if (!selected) void createSession(null);
      return;
    }
    const generationKind: AiChatGenerationKind = forcedCompression
      ? "chat"
      : activeCommand?.generationKind ?? "chat";
    const contextCompression = forcedCompression || activeCommand?.id === "contextCompression";
    const securityReview = !contextCompression && reviewScope !== null;
    const planning = !contextCompression && planInput !== null;
    if (planning && !planInput) {
      toast.warning("请输入需要规划的目标或问题。");
      return;
    }
    if (securityReview && attachments.length > 0) {
      toast.warning("代码安全审查使用输入框中的文本，请先移除附件。");
      return;
    }
    if (contextCompression && !forcedCompression && attachments.length > 0) {
      toast.warning("压缩上下文时不能附带文件，请先移除当前附件。");
      return;
    }
    if (generationKind === "chat" && !model) {
      toast.warning("请先在模型池中配置一个对话模型。");
      return;
    }
    if (generationKind === "imageGeneration" && !imageModel) {
      toast.warning(imageModelId ? "已选生图模型不可用，请重新选择。" : "请先在模型池中配置一个图像生成模型。");
      return;
    }
    if (!contextCompression && attachmentStatus.warning) {
      toast.warning(attachmentStatus.warning);
      return;
    }
    const commandInput = contextCompression
      ? { content: "/压缩", webSearchEnabled: false }
      : securityReview
        ? { content: [securityReviewTrigger, reviewScope.trim()].filter(Boolean).join("\n"), webSearchEnabled: false }
        : planning
          ? { content: `${planModeTrigger}\n${planInput}`, webSearchEnabled: false }
          : generationKind === "chat"
            ? webSearchCommandInput(continuing ? "继续" : input)
            : { content: input.trim(), webSearchEnabled: false };
    const webSearchEnabled = !contextCompression && !securityReview && !planning && generationKind === "chat"
      && (activeCommand?.id === "webSearch" || commandInput.webSearchEnabled);
    const content = commandInput.content;
    const remoteAttachments = contextCompression ? [] : attachments.flatMap((item) => (item.remote ? [item.remote] : []));
    if (webSearchEnabled && remoteAttachments.some(file => file.mediaType === "application/x-toolbox-binary")) {
      toast.warning("此二进制文件需要 Agent 工具读取，请退出联网搜索命令或移除附件。");
      return;
    }
    if (webSearchEnabled && engine !== "default" && !searchProvider) {
      toast.warning("所选搜索引擎不可用，请重新选择。");
      return;
    }
    if (webSearchEnabled && searchLimit === null) {
      toast.warning("来源保留条数须为 1 到 20 的整数。");
      return;
    }
    if (webSearchEnabled && !content) {
      toast.warning("请在网络搜索命令后补充问题。");
      return;
    }
    if (!content && remoteAttachments.length === 0) return;
    const agentExecution = generationKind === "chat" && !contextCompression
      && !securityReview && !planning
      && (!webSearchEnabled || isAgentWebSearch(content, remoteProject));
    const requestKnowledge = !contextCompression && (continuing || supportsKnowledge) ? knowledge : undefined;
    if (requestKnowledge && !content) {
      toast.warning("请先输入需要检索的问题。");
      return;
    }
    const request: StartAiChatGenerationRequest = {
      ...(requestKnowledge && { knowledge: requestKnowledge }),
      conversationId: selected.id, content,
      modelConfigId: generationKind === "imageGeneration" ? imageModel?.id ?? null : agentExecution ? queuedModelId : null,
      attachmentIds: remoteAttachments.map(attachment => attachment.id), regenerateAssistantMessageId: null,
      webSearchEnabled, generationKind, contextCompression,
      ...(webSearchEnabled && (searchProvider || searchLimit != null) ? {
        webSearchOptions: {
          ...(searchProvider && { provider: searchProvider }),
          ...(searchLimit != null && { resultLimit: searchLimit }),
        },
      } : {}),
      mcpPluginIds: agentExecution && !webSearchEnabled ? selectedMcpPluginIds : [],
      commandPermission,
      extraBodySelections: generationKind === "imageGeneration" ? buildExtraBodySelections(imageExtraControls, imageSelectionState)
        : generationKind === "chat" && !contextCompression
        ? buildExtraBodySelections(extraBodyControls, extraBodySelectionState) : [],
      imageGenerationOptions: generationKind === "imageGeneration" ? imageGenerationOptions : null,
    };
    if (runningAgent) {
      try {
        agentMessageQueue.add({
          conversationId: selected.id, content, immediate: false, modelConfigId: request.modelConfigId ?? null,
          commandPermission, mcpPluginIds: [], extraBodySelections: request.extraBodySelections ?? [],
          ...(request.knowledge && { knowledge: request.knowledge }),
          command: { kind: "generation", options: {
            generationKind, contextCompression, webSearchEnabled,
            ...(request.webSearchOptions && { webSearchOptions: request.webSearchOptions }),
            imageGenerationOptions: request.imageGenerationOptions ?? null,
          } },
        });
      } catch (error) { toast.error(errorMessage(error)); return; }
    }
    if (!forcedCompression && !continuing) {
      setInput("");
      clearDraftAttachments(false);
      if (!isImageCommand) setActiveCommandId(null);
      setTranslationMode(false);
    }
    if (runningAgent) return;
    keepConversationAtBottomAfterSend(conversationScrollContextRef.current);
    try {
      await startMessage(request, remoteAttachments, agentExecution);
    } catch (error) {
      if (!isCancellationError(error)) {
        if (generationKind === "chat") showStartFailure(error);
        else toast.error(errorMessage(error));
      }
    }
  };

  const openKnowledge = useCallback<OpenKnowledge>(tab => {
    showKnowledge(tab);
    setCompanionView(view => view === "closed" ? "split" : view);
  }, [showKnowledge]);

  const showCompanionTab = (kind: CompanionTabKind | "new") => {
    setModelMenuSurface(null);
    setCommandMenuDismissed(true);
    setPromptPickerOpen(false);
    openCompanionTab(kind, undefined, activeProject ? selectedGroup : undefined);
    setCompanionView((view) => view === "closed" ? "split" : view);
  };

  const appendSelectionToComposer = (text: string) => {
    const next = appendReplySelection(input, text);
    if (companionExpanded) {
      revealPrimaryOnSplit.current = true;
      setCompanionView("split");
    }
    pendingComposerFocusRef.current = "primary";
    setActiveComposerSurface("primary");
    setInput(next);
  };

  const openReplyCompanion = (kind: CompanionTabKind, content: string) => {
    setModelMenuSurface(null);
    setCommandMenuDismissed(true);
    setPromptPickerOpen(false);
    setMcpPickerOpen(false);
    openCompanionTab(kind, content);
    setCompanionView((view) => view === "closed" ? "split" : view);
  };

  const previewReplyFile = useCallback((conversationId: string, path: string) => {
    previewFile(conversationId, path);
    setCompanionView(view => view === "closed" ? "split" : view);
  }, [previewFile]);

  const replyContextActions = {
    fileConversationId: selected?.id ?? null,
    onAppendToComposer: appendSelectionToComposer,
    onPreviewFile: previewReplyFile,
    onOpenSideBrowser: (url: string) => openReplyCompanion("browser", url),
    onAskSideChat: (text: string) => openReplyCompanion("chat", text),
  };

  const checkRejectedAgentStop = async (task: AiChatTask) => {
    const { conversationId, taskId, assistantMessageId } = task;
    const current = () => mountedRef.current && activeTasksRef.current[conversationId]?.taskId === taskId;
    if (!current()) return;
    const channel = new Channel<AiChatStreamEvent>();
    channel.onmessage = handleStreamEvent;
    const live = await commandData(commands.subscribeAiChatTask({ conversationId }, channel)).catch(() => null);
    if (live) {
      if (current()) setSubscriptionRevision(value => value + 1);
      else void commandData(commands.detachAiChatTask({
        conversationId, taskId: live.taskId, channelId: channel.id,
      })).catch(() => undefined);
      return;
    }
    if (!current()) return;
    const page = await latestMessages(conversationId).catch(() => null);
    const reply = page?.items.find(message => message.id === assistantMessageId);
    if (!current() || !page || !reply || reply.status === "streaming") return;
    appendCachedMessages(queryClient, conversationId, page.items);
    upsertCachedMessage(queryClient, conversationId, reply);
    settleCancelledTask(conversationId, taskId, assistantMessageId);
  };

  const stop = async () => {
    const conversationId = selectedIdRef.current;
    if (!conversationId) return;
    const task = activeTasksRef.current[conversationId];
    const pending = pendingRef.current[conversationId];
    if (pending?.stopping) return;
    agentMessageQueue.hold(conversationId);
    if (pending?.agentExecution && pending.start && !pending.started) {
      // The host can commit the messages before either the start result or the first stream event arrives.
      pending.stopping = true;
      const [started, cancelled] = await Promise.allSettled([
        pending.start, commandData(commands.cancelAiChatTask({ conversationId })),
      ]);
      if (!mountedRef.current || pendingRef.current[conversationId] !== pending) return;
      const live = started.status === "fulfilled" ? started.value : activeTasksRef.current[conversationId];
      if (cancelled.status === "rejected" && live) {
        await checkRejectedAgentStop(live);
        pending.stopping = false;
        return;
      }
      return pauseInterruptedStart(pending, live);
    }
    if (!task && startingIds.has(conversationId)) {
      pendingStopConversationIdsRef.current.add(conversationId);
    }
    if (task?.agentExecution && pending) pending.stopping = true;
    try {
      await commandData(commands.cancelAiChatTask({ conversationId }));
      const settledTask = task ?? activeTasksRef.current[conversationId];
      settleCancelledTask(
        conversationId,
        settledTask?.taskId,
        settledTask?.assistantMessageId,
      );
    } catch (error) {
      const settledTask = task ?? activeTasksRef.current[conversationId];
      if (settledTask?.agentExecution) {
        await checkRejectedAgentStop(settledTask);
        if (pending) pending.stopping = false;
        return;
      }
      settleCancelledTask(
        conversationId,
        settledTask?.taskId,
        settledTask?.assistantMessageId,
      );
      toast.error(errorMessage(error));
    }
  };

  const latestAssistantMessage = [...selectedMessages].reverse().find(
    message => message.role === "assistant" && !message.contextCompression && !message.beforeSteering,
  );
  const newestUsageMessage = selected
    ? [...storedMessages].reverse().find(
        (message) => message.role === "assistant" && usedMessageTokens(message) !== null,
      )
    : undefined;
  const usageMessage = newestUsageMessage?.contextCompression && latestAssistantMessage
    && usedMessageTokens(latestAssistantMessage) !== null
    && Date.parse(latestAssistantMessage.updatedAt) > Date.parse(newestUsageMessage.updatedAt)
    ? latestAssistantMessage : newestUsageMessage;
  const usedTokens = usageMessage ? usedMessageTokens(usageMessage) : null;
  const usageModel = chatModels.find((candidate) => candidate.id === activeTask?.modelConfigId) ?? model;
  const contextLimit = chatContextLimit(usageModel, usageMessage?.usage.contextLimit);
  const showPendingMessage = selected && startingIds.has(selected.id)
    && !storedMessages.some(message => message.status === "streaming");
  const pendingCompression = Boolean(
    (showPendingMessage && pendingTask?.request.contextCompression)
    || (activeTask?.contextCompression
      && !storedMessages.some(message => message.id === activeTask.assistantMessageId)),
  );
  const scroll = useMemo(() => {
    if (!selectedId) return null;
    const previous = readPageMetadata<{ conversationId: string; top: number; bottom: boolean } | null>(
      "/ai/chat", "scroll", null,
    );
    return previous?.conversationId === selectedId ? previous : { conversationId: selectedId, top: 0, bottom: true };
  }, [selectedId]);
  usePageMetadata("/ai/chat", "scroll", scroll);
  const conversationViewport = conversationStage?.querySelector<HTMLElement>(
    ".ai-element-conversation__viewport",
  ) ?? null;
  useLayoutEffect(() => {
    if (!drawingChat || !scroll || !conversationViewport) return;
    const node = conversationViewport;
    // On remount the history sentinel can intersect before StickToBottom's first frame.
    if (scroll.bottom) node.scrollTop = node.scrollHeight;
    let restoring = !scroll.bottom;
    const stop = () => { restoring = false; observer.disconnect(); };
    const capture = () => {
      if (restoring || node.clientHeight === 0) return;
      scroll.top = Math.max(0, node.scrollTop);
      scroll.bottom = node.scrollHeight - node.clientHeight - node.scrollTop <= 4;
    };
    const restore = () => {
      if (!restoring) return;
      conversationScrollContextRef.current?.stopScroll();
      node.scrollTop = scroll.top;
      if (node.scrollTop >= scroll.top) stop();
    };
    const observer = new ResizeObserver(restore);
    if (restoring && node.firstElementChild) observer.observe(node.firstElementChild);
    restore();
    node.addEventListener("scroll", capture, { passive: true });
    node.addEventListener("pointerdown", stop);
    node.addEventListener("wheel", stop, { passive: true });
    node.addEventListener("keydown", stop);
    return () => {
      capture();
      stop();
      node.removeEventListener("scroll", capture);
      node.removeEventListener("pointerdown", stop);
      node.removeEventListener("wheel", stop);
      node.removeEventListener("keydown", stop);
    };
  }, [drawingChat, scroll, conversationViewport]);
  const loadEarlierMessages = useCallback(async () => {
    if (
      !conversationViewport ||
      !messagesQuery.hasPreviousPage ||
      messagesQuery.isFetchingPreviousPage
    ) return;
    pendingScrollAnchorRef.current = {
      scrollHeight: conversationViewport.scrollHeight,
      scrollTop: conversationViewport.scrollTop,
    };
    try {
      await messagesQuery.fetchPreviousPage();
    } catch (error) {
      pendingScrollAnchorRef.current = null;
      toast.error(errorMessage(error));
    }
  }, [
    conversationViewport,
    messagesQuery.fetchPreviousPage,
    messagesQuery.hasPreviousPage,
    messagesQuery.isFetchingPreviousPage,
  ]);

  useLayoutEffect(() => {
    const anchor = pendingScrollAnchorRef.current;
    if (!anchor || !conversationViewport) return;
    conversationViewport.scrollTop =
      anchor.scrollTop + conversationViewport.scrollHeight - anchor.scrollHeight;
    pendingScrollAnchorRef.current = null;
  }, [conversationViewport, messagesQuery.data?.pages.length, selectedMessages.length]);

  useEffect(() => {
    const sentinel = loadEarlierRef.current;
    if (!sentinel || !conversationViewport || !messagesQuery.hasPreviousPage) return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry?.isIntersecting) void loadEarlierMessages();
      },
      { root: conversationViewport, rootMargin: "200px 0px 0px", threshold: 0 },
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [conversationViewport, loadEarlierMessages, messagesQuery.hasPreviousPage]);

  const sentView = useRef(false);
  const canTransfer = !residency.blocked && !loadingConversations && !saving
    && !isUploading && !creatingSession && !translating && !regeneratingTranslationMessageId
    && !selectingChatModel && !replyDraft.dirty && !projectDraft.dirty
    && !stoppedStarts.size && !startingIds.size && !queuedMessages.some(item => item.dragging || item.status === "sending")
    && !companionTabs.some(tab => tab.kind !== "new" && tab.kind !== "chat" && tab.kind !== "knowledge")
    && engine === "default" && limitDraft === null;
  const prepareView = useEffectEvent(() => {
    if (!residency.owner || sentView.current || chatBlocked()) return;
    const tabs = sideSessions.snapshot(companionTabs);
    if (!tabs || attachments.some(item => !item.remote)) return;
    const queue = agentMessageQueue.transfer(activeTasksRef.current);
    if (!queue) return;
    sentView.current = true;
    if (selectedId) trimCachedMessagePages(queryClient, selectedId, maxCachedPagesPerConversation);
    const preview = sessions.slice(0, conversationPageSize);
    if (selected && !preview.includes(selected)) preview.push(selected);
    queryClient.setQueryData(conversationPreviewKey, preview);
    void residency.transfer({
      version: 1, conversationId: selectedId, command: activeCommandId, input,
      ...(knowledge && { knowledge }),
      attachments: attachments.flatMap(item => item.remote ? [item.remote] : []),
      translationMode, translationProvider, translationTargetLanguage,
      imageModelId, imageOptions: imageOptionsByModel, extraBody: extraBodySelectionsByScope,
      teamDrafts: Object.fromEntries(teamDrafts), companionView, activeTabId: activeCompanionTabId,
      tabs, queue, ...sideSessions.positions, recent: [],
      acknowledgedFailures: [...shownFailures.current].slice(-64),
    });
  });
  useEffect(() => {
    if (visible) sentView.current = false;
    else if (canTransfer) prepareView();
  }, [visible, canTransfer, residency.owner]);

  const renderComposer = (surface: ComposerSurface) => {
    const surfaceCommandMenuOpen =
      commandMenuOpen && activeComposerSurface === surface;
    const surfacePromptPickerOpen =
      promptPickerOpen && activeComposerSurface === surface;
    const surfaceMcpPickerOpen = mcpPickerOpen && activeComposerSurface === surface;
    const surfaceSkillMenuOpen = skillMenuOpen && activeComposerSurface === surface;
    const surfaceComposerMenuOpen = surfaceCommandMenuOpen || surfacePromptPickerOpen || surfaceMcpPickerOpen || surfaceSkillMenuOpen;
    const commandMenuListId = `ai-chat-command-menu-list-${surface}`;
    const surfaceFileInputRef = primaryFileInputRef;
    const selectedTranslationConfig = eligibleTranslationProviderConfigs.find(
      (provider) => provider.provider === translationProvider,
    ) ?? null;
    const translationTargetLanguages =
      selectedTranslationConfig?.capabilities.targetLanguages ?? [];
    const hasQueueContent = Boolean(input.trim() || reviewScope !== null || activeCommandId === "contextCompression");
    const threadReferences = translationMode || activeCommandId === "contextCompression" || isImageCommand || reviewScope !== null
      ? []
      : detectThreadReferences(input).filter(id => id !== selected?.id);
    const commandLabel = translationMode ? "翻译" : activeCommand?.label ?? (skill ? skillInvocationLabel(skill.trim()) : null);
    const planMessage = selected && !startingIds.has(selected.id)
      && (!activeTask || activeTask.assistantMessageId === latestAssistantMessage?.id)
      ? latestAssistantMessage?.sourceReply ?? latestAssistantMessage : null;
    const form = (
      <form
        className="ai-chat-composer"
        ref={surface === "primary" ? primaryComposerRef : sideComposerRef}
        onSubmit={send}
        onFocusCapture={() => setActiveComposerSurface(surface)}
        {...composerDropHandlers(uploadFiles, text => {
          try {
            setInput(appendReplySelection(input, text));
            pendingComposerFocusRef.current = surface;
            setActiveComposerSurface(surface);
          } catch (error) { toast.warning(errorMessage(error)); }
        }, !isGenerating && !isUploading && !translating)}
      >
        {supportsKnowledge && knowledge && <KnowledgeSelectionBar selection={knowledge} onChange={setKnowledge} />}
        {threadReferences.length > 0 && (
          <div className="ai-chat-composer__attachments text-muted-foreground text-xs" role="status">
            已识别 {threadReferences.length} 个会话引用{runningAgent ? "，将在新一轮读取" : ""}
          </div>
        )}
        {attachments.length > 0 && (
          <div className="ai-chat-composer__attachments">
            <Attachments variant="grid">
              {attachments.length > 3 && (
                <button type="button" className="ai-chat-clear-attachments" aria-label="清空附件" title="清空附件"
                  disabled={isUploading} onClick={() => void clearAttachments()}>
                  <ListX size={17} />
                </button>
              )}
              {attachments.map((attachment) => {
                const data: AttachmentData = {
                  id: attachment.localId,
                  type: "file",
                  filename: attachment.file.name,
                  byteSize: attachment.file.size,
                  ...videoReader(attachment.file.name, attachment.localId, attachment),
                  mediaType: inferAttachmentMediaType(
                    attachment.file.name,
                    attachment.file.type,
                  ),
                  url: attachment.previewUrl ?? "",
                  ...(attachment.previewUrl ? { previewUrl: attachment.previewUrl } : {}),
                };
                const interactionProps = {
                  ...(attachment.uploading || preparing
                    ? {}
                    : { onRemove: () => void removeAttachment(attachment) }),
                };
                return (
                  <Attachment data={data} key={attachment.localId} {...interactionProps}>
                    <AttachmentPreview />
                    <AttachmentInfo />
                    {attachment.uploading ? (
                      <LoaderCircle className="ai-element-attachment__loading is-spinning" size={13} />
                    ) : (
                      <AttachmentRemove label={`移除 ${attachment.file.name}`} />
                    )}
                  </Attachment>
                );
              })}
            </Attachments>
            {attachmentStatus.near && <span className="ai-chat-attachment-size">{attachmentStatus.label}</span>}
          </div>
        )}
        <ComposerCommandMenu
          commands={commandMatches}
          skillPicker={surfaceSkillMenuOpen ? {
            items: skillMatches,
            selectedId: highlightedSkill?.id ?? null,
            status: installedSkills.isPending ? "正在读取已安装的 Skill…"
              : installedSkills.isError ? "无法读取已安装的 Skill"
              : skillQuery ? "没有匹配的 Skill" : "尚未安装 Skill",
            onHighlight: setSelectedSkillId,
            onSelect: selectSkill,
          } : undefined}
          content={surfaceMcpPickerOpen ? (
            <McpPicker listId={commandMenuListId} selectedIds={selectedMcpPluginIds}
              disabled={!canUseCommands || !selected}
              onSelectionChange={setSelectedMcpPluginIds} />
          ) : surfacePromptPickerOpen ? (
            <PromptPicker listId={commandMenuListId} onSelect={selectPrompt} />
          ) : undefined}
          listId={commandMenuListId}
          matchComposerWidth={surfacePromptPickerOpen || surfaceMcpPickerOpen}
          composerAnchorRef={surface === "primary" ? primaryComposerRef : sideComposerRef}
          anchorToComposer={surfaceCommandMenuOpen || surfaceMcpPickerOpen || surfaceSkillMenuOpen}
          onOpenChange={(open) => {
            if (open) setActiveComposerSurface(surface);
            if (!open) {
              setCommandMenuDismissed(true);
              setPromptPickerOpen(false);
              setMcpPickerOpen(false);
            }
          }}
          onSelect={selectComposerCommand}
          onSelectedIdChange={setSelectedCommandId}
          open={surfaceComposerMenuOpen}
          selectedId={selectedCommandId}
        >
          <div
            className="ai-chat-composer__input"
            data-command={commandLabel ?? undefined}
          >
            {(activeCommand || translationMode || skill) && (
              <span className="ai-chat-command-token" title={commandLabel ?? undefined}>
                {translationMode ? <Languages aria-hidden="true" size={18} />
                  : activeCommand ? <ComposerCommandIcon id={activeCommand.id} /> : <Sparkles size={18} />}
                <span>{commandLabel}</span>
              </span>
            )}
            <textarea
              ref={(node) => {
                composerTextareaRefs.current[surface] = node;
              }}
              aria-autocomplete={surfaceComposerMenuOpen ? "list" : undefined}
              aria-controls={surfaceComposerMenuOpen ? commandMenuListId : undefined}
              aria-expanded={surfaceComposerMenuOpen}
              aria-haspopup={surfaceMcpPickerOpen ? "dialog" : "listbox"}
              role="combobox"
              value={stripUserSkillPrefix(input.slice(skill.length))}
              onChange={(event) => {
                setActiveComposerSurface(surface);
                if (!skill && /^\/mcp$/iu.test(event.target.value.trim()) && canUseCommands) {
                  const command = composerCommand("mcp");
                  if (command) selectComposerCommand(command);
                  return;
                }
                setInput(skill + event.target.value);
                setCommandMenuDismissed(false);
                setPromptPickerOpen(false);
                setMcpPickerOpen(false);
              }}
              onPaste={(event) => void pasteAttachments(event)}
              placeholder={composerPreferences.placeholder ?? (runningAgent ? (steerOnSubmit ? "输入给当前 Agent 的补充消息…" : "输入下一条排队消息…") : translationMode
                ? "输入需要翻译的原文…"
                : activeCommand
                ? isImageCommand && attachments.length > 0
                  ? "描述你想如何修改这些图片…"
                  : activeCommand.promptPlaceholder
                : model
                  ? selected?.agentMode ? "输入消息，或输入 / 使用命令、$ 选择 Skill…" : "输入消息，或输入 / 使用命令…"
                  : "请先配置对话模型")}
              onKeyDown={handleComposerKeyDown}
            />
          </div>
        </ComposerCommandMenu>
        <footer>
          <div className="ai-chat-composer__tools">
            <ChatAttachmentMenu selection={knowledge} onChange={setKnowledge} onAttach={() => selectFiles(surfaceFileInputRef.current)}
              preparing={preparing} disabled={translating || isUploading || translationMode || (isGenerating && !runningAgent)}
              fileDisabled={activeCommand?.allowsAttachments === false || reviewScope !== null || isGenerating}
              knowledgeDisabled={!supportsKnowledge} />
            <input
              ref={surfaceFileInputRef}
              type="file"
              multiple
              hidden
              accept={isImageCommand
                ? EDIT_ATTACHMENT_INPUT_ACCEPT
                : agentAttachmentAccept(format)}
              onChange={(event) => void changeAttachments(event)}
            />
            {selected?.agentMode && !translationMode && (
              <Select
                disabled={isGenerating}
                value={commandPermission}
                onValueChange={(value) => {
                  if (value === "askApproval" || value === "fullAccess") setCommandPermission(value);
                }}
              >
                <SelectTrigger
                  size="sm"
                  className="ai-chat-command-permission"
                  aria-label="Agent 执行权限"
                  title={commandPermission === "fullAccess" ? "操作无需手动审批" : "风险操作在执行前询问"}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent side="top" align="start">
                  <SelectItem value="askApproval">帮我批准</SelectItem>
                  <SelectItem value="fullAccess">完全访问</SelectItem>
                </SelectContent>
              </Select>
            )}
            <div className={translationMode ? "ai-chat-translation-controls" : "ai-chat-model"}>
              {translationMode ? (
                <>
                  <Select
                    disabled={!canUseCommands || eligibleTranslationProviderConfigs.length === 0}
                    {...(translationProvider ? { value: translationProvider } : {})}
                    onValueChange={(value) => {
                      const provider = value as TranslationProviderKind;
                      const config = eligibleTranslationProviderConfigs.find(
                        (candidate) => candidate.provider === provider,
                      );
                      setTranslationProvider(provider);
                      if (
                        config
                        && !config.capabilities.targetLanguages.some(
                          (language) => language.code === translationTargetLanguage,
                        )
                      ) {
                        const defaultTarget = translationSettingsQuery.data?.defaultTargetLanguage;
                        setTranslationTargetLanguage(
                          config.capabilities.targetLanguages.find(
                            (language) => language.code === defaultTarget,
                          )?.code
                            ?? config.capabilities.targetLanguages[0]?.code
                            ?? "",
                        );
                      }
                    }}
                  >
                    <SelectTrigger
                      aria-label="翻译供应商"
                      className="ai-chat-translation-select"
                      size="sm"
                      title={
                        selectedTranslationConfig
                          ? `${translationProviderLabel(selectedTranslationConfig.provider)}；自动检测${selectedTranslationConfig.capabilities.supportsAutoDetect ? "可用" : "不可用"}`
                          : "没有已启用且配置成功的翻译供应商"
                      }
                    >
                      <SelectValue placeholder="选择供应商" />
                    </SelectTrigger>
                    <SelectContent>
                      {eligibleTranslationProviderConfigs.map((provider) => (
                        <SelectItem key={provider.provider} value={provider.provider}>
                          {translationProviderLabel(provider.provider)}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  <Select
                    disabled={!canUseCommands || translationTargetLanguages.length === 0}
                    {...(translationTargetLanguage ? { value: translationTargetLanguage } : {})}
                    onValueChange={setTranslationTargetLanguage}
                  >
                    <SelectTrigger
                      aria-label="目标语言"
                      className="ai-chat-translation-select"
                      size="sm"
                      title="目标语言"
                    >
                      <SelectValue placeholder="目标语言" />
                    </SelectTrigger>
                    <SelectContent>
                      {translationTargetLanguages.map((language) => (
                        <SelectItem key={language.code} value={language.code}>
                          {language.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </>
              ) : (
                <AgentModelSelector
                  composer
                  title={isImageCommand ? "生图模型" : "对话模型"}
                  triggerTitle={isImageCommand ? "选择生图模型" : runningAgent ? "选择下一条消息的模型" : undefined}
                  models={pickerModels}
                  value={pickerModel?.id ?? null}
                  allowInherit={false}
                  disabled={isImageCommand ? !canUseCommands : selectingChatModel || (isGenerating && !runningAgent) || !selected}
                  open={modelMenuSurface === surface}
                  onOpenChange={(open) => {
                    setActiveComposerSurface(surface);
                    setModelMenuSurface(open ? surface : null);
                  }}
                  onSelect={id => {
                    if (!id) return;
                    if (isImageCommand) {
                      setImageModelId(id);
                      setModelMenuSurface(null);
                    } else void selectModel(id);
                  }}
                />
              )}
            </div>
            {searchMode && <>
              <Select value={engine} onValueChange={setEngine} disabled={searchSettings.isPending || !canUseCommands}>
                <SelectTrigger size="sm" className="ai-chat-command-permission" aria-label="搜索引擎"
                  title={searchSettings.isError ? "搜索设置读取失败" : "本次搜索引擎"}>
                  <SelectValue placeholder="选择搜索引擎" />
                </SelectTrigger>
                <SelectContent side="top" align="start">
                  <SelectItem value="default">{defaultEngine ? providerLabel(defaultEngine) + "（默认）" : "请选择引擎"}</SelectItem>
                  {engines.filter(item => item.provider !== defaultEngine).map(item => <SelectItem value={item.provider} key={item.provider}>
                    {providerLabel(item.provider)}
                  </SelectItem>)}
                  {!engines.length && <SelectItem value="unavailable" disabled>请先在设置中启用搜索引擎</SelectItem>}
                </SelectContent>
              </Select>
              <label className="ai-chat-search-limit" title="本次保留 1–20 条搜索结果，实际引用数量取决于可用来源和模型上下文">
                来源
                <input type="number" inputMode="numeric" min={1} max={20} step={1} required
                  aria-label="来源保留条数" aria-invalid={searchLimit === null}
                  disabled={!searchSettings.data || !canUseCommands}
                  value={limitDraft ?? searchSettings.data?.resultLimit ?? ""}
                  onChange={event => setLimitDraft(event.target.value)}
                  onKeyDown={event => {
                    if (event.key === "Escape") setLimitDraft(null);
                    if (event.key === "Enter") {
                      event.preventDefault();
                      composerTextareaRefs.current[surface]?.focus();
                    }
                  }} />
                条
              </label>
            </>}
            {!translationMode && isImageCommand && (
              <ComposerParameterControls
                controls={imageGenerationControls}
                selectedItemIds={(control) => selectedImageGenerationOption(
                  imageGenerationOptions,
                  control.controlId,
                )}
                onChange={(controlId, selectedItemIds) => {
                  setImageOptionsByModel(current => ({
                    ...current,
                    [imageOptionKey]: updateImageGenerationOption(current[imageOptionKey] ?? defaultImageGenerationOptions,
                      controlId, selectedItemIds[0]),
                  }));
                }}
              />
            )}
            {!translationMode && (
              <ComposerParameterControls
                controls={isImageCommand ? imageExtraControls : extraBodyControls}
                selectedItemIds={(control) => effectiveExtraBodySelectedItemIds(
                  control,
                  (isImageCommand ? imageSelectionState : extraBodySelectionState)[control.controlId],
                )}
                onChange={(controlId, selectedItemIds) => {
                  if (!pickerScope) return;
                  setExtraBodySelectionsByScope((current) => {
                    const next = {
                      ...current,
                      [pickerScope]: {
                        ...(current[pickerScope] ?? {}),
                        [controlId]: selectedItemIds,
                      },
                    };
                    const scopes = Object.keys(next);
                    if (scopes.length > maxExtraBodySelectionScopes) {
                      const oldest = scopes.find((scope) => scope !== pickerScope);
                      if (oldest) delete next[oldest];
                    }
                    return next;
                  });
                }}
              />
            )}
          </div>
          <div className="ai-chat-composer__actions">
            {composerPreferences.showContext && !translationMode && !isImageCommand && (
              <ContextUsagePopup
                maxTokens={contextLimit}
                retained={Boolean(usageMessage?.contextCompression)}
                usage={usageMessage?.usage}
                usedTokens={usedTokens}
                compactDisabled={isGenerating || translating || isUploading || !selected || !model}
                onCompact={() => void send(undefined, { forceContextCompression: true })}
              />
            )}
            {isGenerating && (!runningAgent || !hasQueueContent) ? (
              <button className="ai-chat-send" type="button" onClick={event => { if (event.detail <= 1) void stop(); }} aria-label="停止生成" title="停止生成">
                <Square size={14} />
              </button>
            ) : canContinue ? (
              <button className="ai-chat-send" type="button" aria-label="继续任务" title="继续任务"
                disabled={selectingChatModel || !model || loadingConversations}
                onClick={event => { if (event.detail <= 1) void send(undefined, { continueTask: true }); }}>
                <Play aria-hidden="true" size={15} fill="currentColor" />
              </button>
            ) : (
              <button
                className="ai-chat-send"
                type="submit"
                title={runningAgent ? (steerOnSubmit ? "立即发送" : "加入队列") : undefined}
                aria-label={runningAgent ? (steerOnSubmit ? "立即发送" : "加入队列") : translationMode
                  ? "翻译原文"
                  : reviewScope !== null
                    ? "开始代码安全审查"
                    : planInput !== null
                      ? "生成计划"
                      : activeCommand?.id === "contextCompression"
                        ? "压缩上下文"
                        : "发送消息"}
                disabled={runningAgent ? (selectingChatModel || !hasQueueContent || isUploading || attachments.length > 0) : (
                  selectingChatModel ||
                  (translationMode
                    ? !translationProvider || !translationTargetLanguage || !input.trim()
                    : isImageCommand
                    ? !imageModel || !input.trim()
                    : !model || (
                      !input.trim()
                      && attachments.length === 0
                      && activeCommand?.id !== "webSearch"
                      && activeCommand?.id !== "contextCompression"
                      && reviewScope === null
                    )) ||
                  isUploading ||
                  translating ||
                  planInput === ""
                )}
              >
                <SendHorizontal size={16} />
              </button>
            )}
          </div>
        </footer>
      </form>
    );
    const questions = activeTask && questionPanels[activeTask.conversationId];
    const showQuestions = activeTask && questions?.taskId === activeTask.taskId && activeTask.status !== "cancelling";
    return (
      <div className="ai-chat-agent-composer">
        {showQuestions && !questions.batch.authorizationImage && renderTaskQuestions(activeTask, questions.batch)}
        {!!selectedQueue.length && <AgentMessageQueuePanel key={selectedId} items={selectedQueue} activeModelConfigId={activeAgentModelId} />}
        {selected && <div className="ai-chat-agent-dock">
          <AgentScopePicker
            additionalDirectory={selected?.additionalDirectory ?? null}
            disabled={isGenerating || creatingSession}
            groupId={selected?.groupId ?? null}
            groups={groups}
            onSelect={(value) => void changeAgentScope(value)}
          />
          {planMessage && <AgentFileChanges key={`changes:${planMessage.conversationId}:${planMessage.id}`} conversationId={planMessage.conversationId}
            messageId={planMessage.id} calls={planMessage.toolCalls} />}
          {planMessage?.todos?.length ? (
            <AgentTodoProgress key={`todos:${planMessage.conversationId}:${planMessage.id}`} todos={planMessage.todos}
              settled={planMessage.status !== "streaming"}
              running={planMessage.status === "streaming" && (!activeTask || activeTask.status === "running")} />
          ) : null}
        </div>}
        {form}
      </div>
    );
  };

  const sidebar = (
    <AiChatSidebar
      teamView={teamView}
      teamMount={setTeamMount}
      onTeamSearch={setTeamSearch}
      onTeamView={view => {
        setTeamView(view);
        if (view !== "projects") setWorkspaceView("conversation");
      }}
      groups={groups}
      conversations={sessions}
      models={chatModels}
      selectedId={workspaceView === "conversation" ? selectedId : null}
      schedulesActive={workspaceView === "schedules"}
      schedulesRunning={!!schedules.data?.tasks.some(task => task.running)}
      onOpenSchedules={() => { setTeamView("projects"); setWorkspaceView("schedules"); }}
      activeConversationIds={new Set([
        ...Object.keys(activeTasks),
        ...startingIds,
      ])}
      awaitingInputConversationIds={new Set(
        Object.entries(questionPanels).flatMap(([conversationId, panel]) => {
          const task = activeTasks[conversationId];
          return task && task.taskId === panel.taskId && task.status !== "cancelling" && panel.batch.questions.length > 0
            ? [conversationId]
            : [];
        }),
      )}
      creatingConversation={creatingSession}
      hasMoreConversations={conversationHasMore}
      loadingConversations={loadingConversations}
      loadingMoreConversations={loadingMoreConversations}
      onSelect={(conversation) => {
        showConversationWorkspace();
        selectSession(conversation);
      }}
      onLoadMoreConversations={loadMoreConversations}
      onCreateConversation={async (groupId) => {
        showConversationWorkspace();
        return createSession(groupId);
      }}
      onBranchConversation={conversation => branchSession(conversation, null)}
      onRenameConversation={renameSession}
      onDeleteConversation={deleteSession}
      onSetConversationPinned={setPinned}
      onMoveConversation={moveSession}
      onOpenProject={(project) => void openProject(project)}
      onCreateGroup={createGroup}
      onDetachDirectory={async group => {
        const updated = await commandData(commands.detachAiProjectDirectory({ groupId: group.id }));
        setGroups(current => current.map(item => item.id === updated.id ? updated : item));
        if (group.id === activeProject) projectEntry.leave();
      }}
      onRenameGroup={renameGroup}
      onDeleteGroup={deleteGroup}
      onRefresh={refreshConversations}
      onOpenCreations={() => { setTeamView("projects"); setWorkspaceView("creations"); }}
      creationsActive={workspaceView === "creations"}
      onError={reportSidebarError}
    />
  );

  const sidebarToggle = (
    <button
      aria-expanded={companionOpen}
      aria-label={companionOpen ? "收起侧边栏" : "展开侧边栏"}
      className="icon-button ai-chat-companion-action"
      onClick={() => {
        focusSidebarToggle.current = true;
        setCompanionView((view) => view === "closed" ? "split" : "closed");
      }}
      ref={sidebarToggleRef}
      title={companionOpen ? "收起侧边栏" : "展开侧边栏"}
      type="button"
    >
      {companionOpen ? <PanelRightClose size={16} aria-hidden="true" /> : <PanelRightOpen size={16} aria-hidden="true" />}
    </button>
  );

  return (
    <AiChatWorkspace sidebar={sidebar} saving={saving || (loadingConversations && sessions.length > 0)}>
      {teamView === "projects" && activeTask?.agentExecution && statusTarget && createPortal(
        <span className="ai-chat-agent-status" role="status" aria-live="polite">
          {activeTask.status === "paused" ? "Agent 已暂停" : activeTask.status === "pausing" ? "Agent 正在暂停，等待当前步骤结束" : activeTask.status === "cancelling" ? "Agent 正在取消" : "Agent 正在运行"}
        </span>, statusTarget,
      )}
      <main className="ai-chat-main" ref={chatViewportRef}>
        {teamView !== "projects" && (
          <Suspense fallback={loadingTeam}>
            {TeamSpace ? (
              <TeamSpace query={teamSearch} positions={sideSessions.positions} drafts={teamDrafts} view={teamView} onView={setTeamView} mount={teamMount} models={chatModels} projects={groups} />
            ) : loadingTeam}
          </Suspense>
        )}
        {teamView !== "projects" ? null : workspaceView === "schedules" ? (
          <AiSchedules onClose={showConversationWorkspace} schedules={schedules} models={chatModels} model={model} parameters={extraBodySelectionState}
            onOpen={async id => {
              try {
                const page = await commandData(commands.listAiChatConversations({ cursor: null, includeConversationId: id, limit: 1 }));
                const session = [...page.items, page.included].find(item => item?.id === id);
                if (!session) return toast.error("执行会话已删除");
                showConversationWorkspace();
                selectSession(session);
              } catch (error) { toast.error(errorMessage(error)); }
            }} />
        ) : workspaceView === "creations" ? (
          visible && <GeneratedImageHistory positions={sideSessions.positions}
            onClose={showConversationWorkspace}
            onOpenConversation={(conversation) => {
              showConversationWorkspace();
              selectSession(conversation);
            }}
          />
        ) : null}
        <ResizablePanelGroup
          hidden={!showingConversation}
          className="ai-chat-main__panels"
          data-view={companionView}
          style={{ minWidth: companionSplit ? `calc(${chatPaneMinSize} * 2 + 1px)` : undefined,
            ...(showingConversation ? {} : { display: "none" }) }}
          orientation="horizontal"
        >
          <ResizablePanel defaultSize="62%" minSize={companionSplit ? chatPaneMinSize : 0} hidden={companionExpanded} disabled={!companionSplit}>
            <section className="ai-chat-primary-pane" aria-label="文本对话" data-reply-menu-boundary>
              <header className="ai-chat-main__header">
                <div>
                  <h1>{selected?.title ?? "选择或新建会话"}</h1>
                </div>
                <div className="ai-chat-main__header-actions">
                  {drawingChat && !companionExpanded && (
                    <ChatArtifactsButton key={selected?.id} conversationId={selected?.id}
                      pageSize={messagePageSize} messages={storedMessages}
                      latestPage={messagesQuery.data?.pages.at(-1) ?? (messagesQuery.isError ? null : undefined)}
                      onOpenItem={target => {
                        openSummaryItem(target);
                        setCompanionView(view => view === "closed" ? "split" : view);
                      }} />
                  )}
                  {!companionOpen && sidebarToggle}
                </div>
              </header>
        {drawingChat && !companionExpanded && <div className="ai-chat-stage" ref={setConversationStage}>
          <aside className="ai-chat-navigation-rail ai-chat-navigation-rail--messages">
            <UserMessageLineNav
              messages={selectedMessages}
              scrollRoot={conversationViewport}
            />
          </aside>
          {selected && messagesQuery.isPending ? (
            <div className="ai-chat-conversation loading-state" role="status">
              <LoaderCircle className="is-spinning" size={18} aria-hidden="true" />
              正在加载最新消息…
            </div>
          ) : (
          <Conversation
            key={selectedId ?? "empty"}
            className="ai-chat-conversation"
            data-reply-preview-boundary
            contextRef={conversationScrollContextRef}
            initial={scroll?.bottom === false ? false : "instant"}
            resize="smooth"
            aria-live="polite"
          >
            <ConversationContent scrollClassName="ai-element-conversation__viewport">
              {selected && messagesQuery.hasPreviousPage && (
                <div className="ai-chat-load-earlier" ref={loadEarlierRef} aria-live="polite">
                  {messagesQuery.isFetchingPreviousPage && (
                    <><LoaderCircle className="is-spinning" size={14} />正在加载更早消息…</>
                  )}
                </div>
              )}
              {selected && messagesQuery.isError && (
                <button
                  className="ai-chat-load-earlier"
                  type="button"
                  onClick={() => void messagesQuery.refetch()}
                >
                  消息加载失败，点击重试
                </button>
              )}
              {!selected ? (
                <ConversationEmptyState
                  description="请从左侧会话面板新建或选择会话。"
                  icon={<Sparkles size={28} />}
                  title="开始一个新对话"
                />
              ) : selectedMessages.length === 0 && !startingIds.has(selected.id) ? (
                <ConversationEmptyState
                  description="可上传图片、文档、表格或代码，支持的格式取决于当前模型和接口。"
                  icon={<Bot size={28} />}
                  title="有什么可以帮你？"
                />
              ) : (
                selectedMessages.map((message, index) => {
                  if (message.contextCompression) return (
                    <Message from="assistant" key={message.id}>
                      <MessageContent>{renderContextCompressionStatus(message)}</MessageContent>
                    </Message>
                  );
                  if (message.beforeSteering && !message.content.trim() && !message.replySurfaces?.length
                    && !message.toolCalls.some(isVisibleAgentTool)) return null;
                  const knowledgeCitation = message.role === "assistant"
                    ? knowledgeRenderer(knowledgeReceipts(message.sourceReply ?? message), openKnowledge) : undefined;
                  if (message.beforeSteering) return (
                    <Message from="assistant" sources={messageSources(message)} knowledgeCitation={knowledgeCitation}
                      id={messageAnchorId(message.id)} key={message.id}>
                      <ReplyContextMenu {...replyContextActions} enabled>
                        <MessageContent>
                          <AgentExecution imageOwner={{ conversationId: message.conversationId, messageId: message.sourceReply?.id ?? message.id }}
                            segment="beforeSteering" display={processDisplay} calls={message.toolCalls}
                            replySurfaces={message.replySurfaces} onUiAction={appendSelectionToComposer}
                            content={message.content} status={message.status} />
                        </MessageContent>
                      </ReplyContextMenu>
                    </Message>
                  );
                  const deviceQuestion = activeTask?.assistantMessageId === message.id
                    && activeTask.status !== "cancelling"
                    && questionPanels[activeTask.conversationId]?.taskId === activeTask.taskId
                    ? questionPanels[activeTask.conversationId]?.batch : undefined;
                  const following = selectedMessages[index + 1];
                  const answer = following?.role === "assistant" ? following : undefined;
                  const sent = message.role === "user" ? messageCommand(message.content, message.generationKind, !!answer?.webSearch) : null;
                  const source = message.sourceReply ?? message;
                  const thought = thoughts[source.id];
                  const reasoning = thought && !thought.draft ? thought.raw : undefined;
                  const reasoningSegments = thought && !thought.draft ? thought.segments : undefined;
                  const draft = message.status === "streaming" && (thought?.draft ?? isGptModel(usageModel?.modelId))
                    ? thought?.raw ?? "" : undefined;
                  const generatedImage =
                    message.role === "assistant" &&
                    message.generationKind === "imageGeneration";
                  const resultImages = message.role === "assistant"
                    ? message.attachments.filter(attachment => attachment.kind === "image")
                    : [];
                  const otherAttachments = message.role === "assistant"
                    ? message.attachments.filter(attachment => attachment.kind !== "image")
                    : message.attachments;
                  const showAgentExecution = message.role === "assistant"
                    && !generatedImage
                    && (Boolean(message.agentFailureCode) || !!message.replySurfaces?.length || message.toolCalls.some(isVisibleAgentTool)
                      || generationStartsRef.current.has(message.id)
                      || (activeTask?.assistantMessageId === message.id && activeTask.agentExecution
                        && message.status === "streaming"));
                  const searchingWeb = message.status === "streaming" && message.webSearch?.status === "searching";
                  const inputMessage = message.role === "assistant" && message.status === "streaming"
                    ? (activeTask?.assistantMessageId === message.id
                      ? selectedMessages.find(item => item.id === activeTask.userMessageId)
                      : selectedMessages[index - 1])
                    : undefined;
                  const scanningImage = inputMessage?.role === "user" && inputMessage.attachments.some(item => item.kind === "image");
                  return (
                    <Message from={message.role} sources={messageSources(message)} knowledgeCitation={knowledgeCitation}
                      id={messageAnchorId(message.id)} key={message.id}>
                      {otherAttachments.length > 0 && (
                        <Attachments variant="grid">
                          {otherAttachments.map((attachment) => (
                            <StoredMessageAttachmentCard
                              fromAssistant={message.role === "assistant"}
                              attachment={attachment}
                              key={attachment.id}
                            />
                          ))}
                        </Attachments>
                      )}
                      {message.role === "assistant"
                      && message.status !== "cancelled"
                      && !(message.status === "failed" && message.webSearch?.status === "searching")
                      && message.webSearch && (
                        <WebSearchSources search={message.webSearch} />
                      )}
                      <ReplyContextMenu {...replyContextActions} reply={message} enabled={message.role === "assistant"}>
                        <MessageContent>
                          {!showAgentExecution && (reasoningSegments?.length ? reasoningSegments.map(seg => (
                            <ReasoningText
                              key={seg.id}
                              text={seg.raw}
                              draft={false}
                            />
                          )) : reasoning?.trim() && (
                            <ReasoningText text={reasoning} draft={false} />
                          ))}
                          {!showAgentExecution && draft?.trim() && <ReasoningText text={draft} draft />}
                          {showAgentExecution ? (
                            <AgentExecution
                              draft={draft}
                              preparingSsh={activeTask?.assistantMessageId === message.id && !!activeTask.preparingSsh}
                              reasoning={reasoning}
                              reasoningSegments={reasoningSegments}
                              replySurfaces={message.replySurfaces}
                              onUiAction={appendSelectionToComposer}
                              imageOwner={{ conversationId: message.conversationId, messageId: source.id }}
                              segment={message.sourceReply ? "afterSteering" : undefined}
                              display={processDisplay}
                              key={generationStartsRef.current.get(message.id) ?? message.id}
                              reconnectAttempt={activeTask?.assistantMessageId === message.id ? reconnections[selected.id] : undefined}
                              terminalStatusInToolbar
                              scanningImage={scanningImage}
                              webSearchStatus={message.webSearch?.status}
                              calls={message.toolCalls}
                              content={message.content}
                              status={message.status}
                              taskStatus={activeTask?.assistantMessageId === message.id ? activeTask.status : undefined}
                              startedAt={generationStartsRef.current.get(message.id)}
                              createdAt={replyGenerationStart(message, selectedMessages[index - 1])}
                              updatedAt={message.updatedAt}
                            />
                          ) : sent ? (
                            <div className="ai-chat-command-message">
                              <UserMessageContent content={sent.content} prefix={
                                sent.command ? <span className="ai-chat-command-token"><ComposerCommandIcon id={sent.command.id} />{sent.command.label}</span>
                                  : sent.skill ? <span className="ai-chat-command-token"><Sparkles size={18} />{skillInvocationLabel(sent.skill)}</span>
                                  : null
                              } />
                            </div>
                          ) : message.content ? (
                            <MessageResponse isAnimating={message.status === "streaming"}>
                              {message.role === "assistant" ? planModeMarkdown(message.content) : message.content}
                            </MessageResponse>
                          ) : message.status === "streaming" && !generatedImage && !searchingWeb ? (
                            draft?.trim() || reasoning?.trim() ? null :
                            scanningImage ? <ImageScanningStatus /> :
                            <Shimmer as="span" className="ai-chat-thinking">
                              正在思考…
                            </Shimmer>
                          ) : null}
                        </MessageContent>
                      </ReplyContextMenu>
                      {activeTask && deviceQuestion?.authorizationImage && renderTaskQuestions(activeTask, deviceQuestion)}
                      {(resultImages.length > 0 || (generatedImage && message.status === "streaming")) && (
                        <GeneratedImageGallery
                          attachments={resultImages}
                          generating={generatedImage && message.status === "streaming"}
                        />
                      )}
                      {message.contextCompressions?.map(renderContextCompressionStatus)}
                      {pendingCompression && message.id === latestAssistantMessage?.id
                        && renderContextCompressionStatus()}
                      <ChatMessageToolbar
                        onOpenSources={sources => {
                          showSources(sources);
                          setCompanionView(view => view === "closed" ? "split" : view);
                        }}
                        message={source}
                        prompt={selectedMessages[index - 1]}
                        remoteProject={remoteProject}
                        latest={message.id === latestAssistantMessage?.id}
                        busy={isGenerating || translating}
                        copied={copiedMessageId === message.id}
                        retranslating={regeneratingTranslationMessageId === message.id}
                        onCopy={text => void copyMessage(message.id, text)}
                        branching={creatingSession}
                        onBranch={() => void branchSession(selected, message.id)}
                        onRegenerate={() => void regenerateMessage(source, selectedMessages[index - 1])}
                      />
                    </Message>
                  );
                })
              )}
              {selected && (pendingCompression ? !latestAssistantMessage : showPendingMessage) && (
                <Message from="assistant">
                  {pendingCompression ? (
                    <MessageContent>
                      {renderContextCompressionStatus()}
                    </MessageContent>
                  ) : pendingTask?.request.generationKind === "imageGeneration" ? (
                    <GeneratedImageGallery attachments={[]} generating />
                  ) : pendingTask?.request.webSearchEnabled ? (
                    <WebSearchSources
                      search={{
                        query: pendingTask.request.content,
                        status: "searching",
                        results: [],
                      }}
                    />
                  ) : pendingTask?.agentExecution ? (
                    <MessageContent>
                      <AgentExecution
                        display={processDisplay}
                        key={selected.id}
                        calls={[]}
                        content=""
                        status="streaming"
                        scanningImage={pendingTask.attachments.some(item => item.kind === "image")}
                        startedAt={pendingTask.startedAt}
                      />
                    </MessageContent>
                  ) : pendingTask?.attachments.some(item => item.kind === "image") ? (
                    <MessageContent><ImageScanningStatus /></MessageContent>
                  ) : (
                    <MessageContent>
                      <Shimmer as="span" className="ai-chat-thinking">
                        正在思考…
                      </Shimmer>
                    </MessageContent>
                  )}
                </Message>
              )}
            </ConversationContent>
            <ConversationScrollButton data-agent-running={activeTask?.agentExecution && activeTask.status === "running"} />
          </Conversation>
          )}
          <aside className="ai-chat-navigation-rail ai-chat-navigation-rail--toc">
            <CurrentResponseToc
              messages={selectedMessages}
              scrollRoot={conversationViewport}
            />
          </aside>
        </div>}
              {renderComposer("primary")}
            </section>
          </ResizablePanel>
          {(companionOpen || companionTabs.length > 0) && (
            <>
              {companionSplit && <AiChatDivider label="调整文本对话与辅助区域宽度" />}
              <ResizablePanel defaultSize="38%" minSize={companionSplit ? chatPaneMinSize : 0} hidden={!companionOpen} disabled={!companionSplit}>
                <AiChatCompanionPanel
                  {...replyContextActions}
                  visible={drawingChat && companionOpen}
                  onOpenKnowledge={openKnowledge}
                  sideSessions={sideSessions}
                  expanded={companionExpanded}
                  project={activeProject ? selectedGroup : undefined}
                  onExpandForFile={() => setCompanionView("expanded")}
                  onToggleExpanded={() => setCompanionView(companionExpanded ? "split" : "expanded")}
                  sidebarToggle={companionOpen && sidebarToggle}
                  activeTabId={activeCompanionTabId}
                  models={chatModels}
                  replyDraft={replyDraft} projectDraft={projectDraft}
                  tabs={companionTabs}
                  messages={storedMessages}
                  onActiveTabChange={(tabId) => {
                    setModelMenuSurface(null);
                    setCommandMenuDismissed(true);
                    setPromptPickerOpen(false);
                    setActiveCompanionTabId(tabId);
                  }}
                  onAddTab={showCompanionTab}
                  onCloseTab={(tabId) => {
                    setModelMenuSurface(null);
                    setCommandMenuDismissed(true);
                    setPromptPickerOpen(false);
                    const tab = companionTabs.find(item => item.id === tabId);
                    const preview = tab?.kind === "browser" ? tab.browser.history.slice().reverse().find(webPreviewUrl) : undefined;
                    if (preview && !companionTabs.some(other => other.id !== tabId && other.kind === "browser"
                      && other.browser.history.includes(preview))) {
                      void commandData(commands.closeAiWebPreview(preview)).catch(() => {});
                    }
                    if (tab?.kind === "chat") {
                      void runWorkspaceOperation("/ai/chat", () => sideSessions.close(tabId))
                        .then(() => closeCompanionTab(tabId), reason => toast.error(errorMessage(reason)));
                    } else closeCompanionTab(tabId);
                  }}
                  onUpdateTab={updateCompanionTab}
                />
              </ResizablePanel>
            </>
          )}
        </ResizablePanelGroup>
      </main>
    </AiChatWorkspace>
  );
}
