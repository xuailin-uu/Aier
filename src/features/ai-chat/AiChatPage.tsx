import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import {
  Bot,
  Check,
  ChevronDown,
  Code2,
  FileText,
  Globe2,
  LoaderCircle,
  Paperclip,
  SendHorizontal,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import {
  type ChangeEvent,
  type DragEvent,
  type FormEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Link } from "react-router-dom";

import { AiChatSidebar } from "./AiChatSidebar";
import { restoreConversationId } from "./sidebar-model";
import { useAiChatSidebarStore } from "./sidebar-store";
import { commandData, errorMessage } from "../local-terminal/ipc";
import {
  commands,
  type AiChatAttachment,
  type AiChatConversation,
  type AiChatGroup,
  type AiChatMessage,
  type AiChatStreamEvent,
  type AiChatTask,
  type AiModel,
} from "../../lib/ipc/bindings";

type ChatSession = AiChatConversation & { messages: AiChatMessage[] };
type DraftAttachment = {
  localId: string;
  file: File;
  previewUrl: string | null;
  remote: AiChatAttachment | null;
  uploading: boolean;
};
type PendingMessage = { content: string; attachments: AiChatAttachment[] };

const maxAttachmentBytes = 40 * 1024 * 1024;
const maxFileBytes = 5 * 1024 * 1024;
const acceptedImage = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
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

function dateLabel(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? ""
    : date.toLocaleDateString("zh-CN", { month: "numeric", day: "numeric" });
}

function toolLabel(tool: AiModel["config"]["builtInTools"][number]): string {
  return {
    webSearch: "联网搜索",
    webExtractor: "网页提取",
    codeInterpreter: "代码解释器",
  }[tool];
}

function isTextFile(file: File): boolean {
  return (
    acceptedText.has(file.type) ||
    /\.(txt|md|json|ts|tsx|js|jsx|css|rs|py|java|go|yaml|yml)$/i.test(file.name)
  );
}

async function fileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("无法读取附件"));
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const separator = result.indexOf(",");
      if (separator < 0) reject(new Error("附件编码失败"));
      else resolve(result.slice(separator + 1));
    };
    reader.readAsDataURL(file);
  });
}

function backendSession(value: AiChatConversation, messages: AiChatMessage[] = []): ChatSession {
  return { ...value, messages };
}

function emptyUsage() {
  return { inputTokens: null, outputTokens: null, contextLimit: null, trimmedTurns: 0 };
}

export function AiChatPage() {
  const [groups, setGroups] = useState<AiChatGroup[]>([]);
  const [sessions, setSessions] = useState<ChatSession[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [input, setInput] = useState("");
  const [attachments, setAttachments] = useState<DraftAttachment[]>([]);
  const [activeTasks, setActiveTasks] = useState<Record<string, AiChatTask>>({});
  const [creatingSession, setCreatingSession] = useState(false);
  const [startingConversationId, setStartingConversationId] = useState<string | null>(null);
  const [usageReset, setUsageReset] = useState<Set<string>>(() => new Set());
  const [notice, setNotice] = useState<string | null>(null);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [modelSearch, setModelSearch] = useState("");
  const fileInputRef = useRef<HTMLInputElement>(null);
  const attachmentsRef = useRef<DraftAttachment[]>([]);
  const pendingRef = useRef<Record<string, PendingMessage>>({});
  const activeTasksRef = useRef<Record<string, AiChatTask>>({});
  const selectedIdRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const creatingSessionRef = useRef(false);
  const discardedDraftsRef = useRef<Set<string>>(new Set());
  const sidebarCollapsed = useAiChatSidebarStore((state) => state.collapsed);
  const setLastActiveConversationId = useAiChatSidebarStore(
    (state) => state.setLastActiveConversationId,
  );
  const reconcileSidebar = useAiChatSidebarStore((state) => state.reconcile);
  const removeConversationMetadata = useAiChatSidebarStore((state) => state.removeConversation);

  const modelsQuery = useQuery({
    queryKey: ["ai", "models"],
    queryFn: () => commandData(commands.listAiModels()),
  });
  const chatModels = useMemo(
    () => (modelsQuery.data ?? []).filter((model) => model.purpose === "chat"),
    [modelsQuery.data],
  );
  const groupedModels = useMemo(() => {
    const query = modelSearch.trim().toLocaleLowerCase();
    const result = new Map<string, AiModel[]>();
    for (const candidate of chatModels) {
      const searchable = `${candidate.providerName} ${candidate.displayName} ${candidate.modelId}`.toLocaleLowerCase();
      if (query && !searchable.includes(query)) continue;
      const values = result.get(candidate.providerName) ?? [];
      values.push(candidate);
      result.set(candidate.providerName, values);
    }
    return [...result.entries()];
  }, [chatModels, modelSearch]);
  const selected = sessions.find((session) => session.id === selectedId) ?? null;
  const model =
    chatModels.find((candidate) => candidate.id === selected?.modelConfigId) ??
    chatModels.find((candidate) => candidate.isDefault) ??
    chatModels[0] ??
    null;
  const attachmentBytes = attachments.reduce((sum, item) => sum + item.file.size, 0);
  const isUploading = attachments.some((item) => item.uploading);
  const hasUnsupportedImage =
    attachments.some((item) => acceptedImage.has(item.file.type)) &&
    !model?.config.capabilities.supportsVision;
  const activeTask = selected ? activeTasks[selected.id] : undefined;
  const isGenerating = Boolean(activeTask) || startingConversationId === selectedId;

  useEffect(() => {
    attachmentsRef.current = attachments;
  }, [attachments]);

  useEffect(() => {
    selectedIdRef.current = selectedId;
  }, [selectedId]);

  useEffect(
    () => () => {
      mountedRef.current = false;
      for (const attachment of attachmentsRef.current) {
        discardedDraftsRef.current.add(attachment.localId);
        if (attachment.previewUrl) URL.revokeObjectURL(attachment.previewUrl);
        if (attachment.remote) {
          void commandData(
            commands.removeAiChatAttachment({ attachmentId: attachment.remote.id }),
          ).catch(() => undefined);
        }
      }
    },
    [],
  );

  const replaceConversation = useCallback((updated: AiChatConversation) => {
    setSessions((current) =>
      current.map((session) =>
        session.id === updated.id ? backendSession(updated, session.messages) : session,
      ),
    );
  }, []);

  const loadMessages = useCallback(async (conversationId: string, beforeSequence?: number) => {
    const messages = await commandData(
      commands.listAiChatMessages({
        conversationId,
        beforeSequence: beforeSequence ?? null,
        limit: 100,
      }),
    );
    setSessions((current) =>
      current.map((session) => {
        if (session.id !== conversationId) return session;
        if (beforeSequence === undefined) return { ...session, messages };
        const known = new Set(session.messages.map((message) => message.id));
        return {
          ...session,
          messages: [...messages.filter((message) => !known.has(message.id)), ...session.messages],
        };
      }),
    );
  }, []);

  const refreshConversations = useCallback(async () => {
    const latest = await commandData(commands.listAiChatConversations());
    setSessions((current) => {
      const messages = new Map(current.map((session) => [session.id, session.messages]));
      return latest.map((session) => backendSession(session, messages.get(session.id) ?? []));
    });
  }, []);

  const handleStreamEvent = useCallback((event: AiChatStreamEvent) => {
    const { conversationId, payload } = event;
    if (payload.type === "started") {
      activeTasksRef.current = {
        ...activeTasksRef.current,
        [conversationId]: payload.task,
      };
      setActiveTasks((current) => ({ ...current, [conversationId]: payload.task }));
      setStartingConversationId((current) => (current === conversationId ? null : current));
      const pending = pendingRef.current[conversationId];
      setSessions((current) =>
        current.map((session) => {
          if (session.id !== conversationId) return session;
          const now = new Date().toISOString();
          const next = [...session.messages];
          if (pending && !next.some((message) => message.id === payload.task.userMessageId)) {
            next.push({
              id: payload.task.userMessageId,
              conversationId,
              sequence: next.length,
              role: "user",
              status: "completed",
              content: pending.content,
              attachments: pending.attachments,
              usage: emptyUsage(),
              createdAt: now,
              updatedAt: now,
            });
          }
          if (!next.some((message) => message.id === payload.task.assistantMessageId)) {
            next.push({
              id: payload.task.assistantMessageId,
              conversationId,
              sequence: next.length,
              role: "assistant",
              status: "streaming",
              content: "",
              attachments: [],
              usage: emptyUsage(),
              createdAt: now,
              updatedAt: now,
            });
          }
          return { ...session, messages: next, updatedAt: now };
        }),
      );
      return;
    }
    if (payload.type === "textDelta") {
      setSessions((current) =>
        current.map((session) => {
          if (session.id !== conversationId) return session;
          const task = activeTasksRef.current[conversationId];
          const assistantId = task?.assistantMessageId;
          if (!assistantId) return session;
          return {
            ...session,
            messages: session.messages.map((message) =>
              message.id === assistantId
                ? {
                    ...message,
                    content: payload.snapshot ? payload.delta : message.content + payload.delta,
                    status: "streaming",
                  }
                : message,
            ),
          };
        }),
      );
      return;
    }
    if (payload.type === "contextTrimmed") {
      setNotice(`本次请求为适配上下文窗口，已裁剪较早的 ${payload.turns} 轮对话。`);
      return;
    }
    if (payload.type === "usage") {
      setUsageReset((current) => {
        const next = new Set(current);
        next.delete(conversationId);
        return next;
      });
      return;
    }
    if (payload.type === "completed" || payload.type === "cancelled") {
      setSessions((current) =>
        current.map((session) =>
          session.id === conversationId
            ? {
                ...session,
                messages: session.messages.some((message) => message.id === payload.message.id)
                  ? session.messages.map((message) =>
                      message.id === payload.message.id ? payload.message : message,
                    )
                  : [...session.messages, payload.message],
                updatedAt: payload.message.updatedAt,
              }
            : session,
        ),
      );
      setActiveTasks((current) => {
        const next = { ...current };
        delete next[conversationId];
        return next;
      });
      delete activeTasksRef.current[conversationId];
      delete pendingRef.current[conversationId];
      return;
    }
    if (payload.type === "failed") {
      setNotice(payload.message);
      const failedAssistantId = activeTasksRef.current[conversationId]?.assistantMessageId;
      setSessions((current) =>
        current.map((session) => {
          if (session.id !== conversationId) return session;
          return {
            ...session,
            messages: session.messages.map((message) =>
              message.id === failedAssistantId ? { ...message, status: "failed" } : message,
            ),
          };
        }),
      );
      setActiveTasks((current) => {
        const next = { ...current };
        delete next[conversationId];
        return next;
      });
      delete activeTasksRef.current[conversationId];
      setStartingConversationId((current) => (current === conversationId ? null : current));
      delete pendingRef.current[conversationId];
      return;
    }
    if (payload.type === "titleUpdated") {
      setSessions((current) =>
        current.map((session) =>
          session.id === conversationId ? { ...session, title: payload.title } : session,
        ),
      );
    }
  }, []);

  useEffect(() => {
    void Promise.all([
      commandData(commands.listAiChatGroups()),
      commandData(commands.listAiChatConversations()),
    ])
      .then(([nextGroups, nextSessions]) => {
        setGroups(nextGroups);
        setSessions(nextSessions.map((session) => backendSession(session)));
        reconcileSidebar(nextGroups, nextSessions);
        const current = selectedIdRef.current;
        const restored = current && nextSessions.some((session) => session.id === current)
          ? current
          : restoreConversationId(
              nextSessions,
              useAiChatSidebarStore.getState().lastActiveConversationId,
            );
        selectedIdRef.current = restored;
        setSelectedId(restored);
        setLastActiveConversationId(restored);
      })
      .catch((error) => setNotice(errorMessage(error)));
  }, [reconcileSidebar, setLastActiveConversationId]);

  useEffect(() => {
    if (!selectedId) return;
    let cancelled = false;
    const channel = new Channel<AiChatStreamEvent>();
    channel.onmessage = (event) => {
      if (!cancelled) handleStreamEvent(event);
    };
    void (async () => {
      try {
        await loadMessages(selectedId);
        if (cancelled) return;
        await refreshConversations();
      } catch (error) {
        if (!cancelled) setNotice(errorMessage(error));
        return;
      }
      if (cancelled) return;
      await commandData(
        commands.subscribeAiChatTask({ conversationId: selectedId }, channel),
      ).catch(() => undefined);
    })();
    return () => {
      cancelled = true;
      channel.onmessage = () => undefined;
    };
  }, [handleStreamEvent, loadMessages, refreshConversations, selectedId]);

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

  const createSession = useCallback(async (groupId: string | null): Promise<ChatSession | null> => {
    if (creatingSessionRef.current) return null;
    creatingSessionRef.current = true;
    setCreatingSession(true);
    clearDraftAttachments(true);
    setNotice(null);
    try {
      const created = await commandData(
        commands.createAiChatConversation({
          title: null,
          groupId,
          modelConfigId:
            chatModels.find((candidate) => candidate.isDefault)?.id ?? chatModels[0]?.id ?? null,
        }),
      );
      const session = backendSession(created);
      setSessions((current) => [session, ...current]);
      selectedIdRef.current = session.id;
      setSelectedId(session.id);
      setLastActiveConversationId(session.id);
      setInput("");
      return session;
    } catch (error) {
      setNotice(errorMessage(error));
      return null;
    } finally {
      creatingSessionRef.current = false;
      setCreatingSession(false);
    }
  }, [chatModels, clearDraftAttachments, setLastActiveConversationId]);

  const selectSession = (conversationId: string) => {
    if (conversationId === selectedId) return;
    clearDraftAttachments(true);
    selectedIdRef.current = conversationId;
    setSelectedId(conversationId);
    setLastActiveConversationId(conversationId);
    setNotice(null);
  };

  const renameSession = async (session: AiChatConversation, title: string) => {
    replaceConversation(
      await commandData(commands.renameAiChatConversation({ conversationId: session.id, title })),
    );
  };

  const deleteSession = async (session: AiChatConversation) => {
    await commandData(commands.deleteAiChatConversation({ conversationId: session.id }));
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

  const createGroup = async (name: string): Promise<AiChatGroup> => {
    const created = await commandData(commands.createAiChatGroup({ name }));
    setGroups((current) => [...current, created]);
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
    return updated;
  };

  const reportSidebarError = useCallback((error: unknown) => {
    setNotice(errorMessage(error));
  }, []);

  const selectModel = async (modelId: string) => {
    if (!selected) return;
    try {
      replaceConversation(
        await commandData(
          commands.setAiChatConversationModel({
            conversationId: selected.id,
            modelConfigId: modelId,
          }),
        ),
      );
      setUsageReset((current) => new Set(current).add(selected.id));
      setModelMenuOpen(false);
      setModelSearch("");
    } catch (error) {
      setNotice(errorMessage(error));
    }
  };

  const uploadFiles = async (files: File[]) => {
    if (isGenerating || isUploading) return;
    let target = selected;
    if (!target) target = await createSession(null);
    if (!target) return;
    let count = attachmentsRef.current.length;
    let total = attachmentsRef.current.reduce((sum, item) => sum + item.file.size, 0);
    for (const file of files) {
      const supported = acceptedImage.has(file.type) || isTextFile(file);
      if (!supported || file.size > maxFileBytes) {
        setNotice(`“${file.name}”不是支持的图片/文本文件，或超过 5MB。`);
        continue;
      }
      if (count >= 8 || total + file.size > maxAttachmentBytes) {
        setNotice("附件最多 8 个，总容量不能超过 40MB。");
        break;
      }
      count += 1;
      total += file.size;
      const draft: DraftAttachment = {
        localId: crypto.randomUUID(),
        file,
        previewUrl: acceptedImage.has(file.type) ? URL.createObjectURL(file) : null,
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
            mediaType: file.type || "text/plain",
            dataBase64: await fileBase64(file),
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
          continue;
        }
        setAttachments((current) =>
          current.map((item) =>
            item.localId === draft.localId ? { ...item, remote, uploading: false } : item,
          ),
        );
      } catch (error) {
        if (draft.previewUrl) URL.revokeObjectURL(draft.previewUrl);
        setAttachments((current) => current.filter((item) => item.localId !== draft.localId));
        setNotice(errorMessage(error));
      }
    }
  };

  const changeAttachments = async (event: ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(event.target.files ?? []);
    event.target.value = "";
    await uploadFiles(files);
  };

  const dropAttachments = async (event: DragEvent<HTMLFormElement>) => {
    event.preventDefault();
    await uploadFiles(Array.from(event.dataTransfer.files));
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
      setNotice(errorMessage(error));
    }
  };

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!selected || isGenerating || isUploading) {
      if (!selected) void createSession(null);
      return;
    }
    if (!model) {
      setNotice("请先在模型池中配置一个对话模型。");
      return;
    }
    if (hasUnsupportedImage) {
      setNotice("当前模型不支持图片，请更换多模态模型或移除图片附件。");
      return;
    }
    const content = input.trim();
    const remoteAttachments = attachments.flatMap((item) => (item.remote ? [item.remote] : []));
    if (!content && remoteAttachments.length === 0) return;
    const channel = new Channel<AiChatStreamEvent>();
    channel.onmessage = handleStreamEvent;
    pendingRef.current[selected.id] = { content, attachments: remoteAttachments };
    setStartingConversationId(selected.id);
    setInput("");
    clearDraftAttachments(false);
    setNotice(null);
    try {
      const task = await commandData(
        commands.startAiChatGeneration(
          {
            conversationId: selected.id,
            content,
            attachmentIds: remoteAttachments.map((attachment) => attachment.id),
          },
          channel,
        ),
      );
      activeTasksRef.current = { ...activeTasksRef.current, [selected.id]: task };
      setActiveTasks((current) => ({ ...current, [selected.id]: task }));
    } catch (error) {
      delete pendingRef.current[selected.id];
      setStartingConversationId(null);
      setNotice(errorMessage(error));
    }
  };

  const stop = async () => {
    if (!activeTask) return;
    try {
      await commandData(commands.cancelAiChatTask({ taskId: activeTask.taskId }));
    } catch (error) {
      setNotice(errorMessage(error));
    }
  };

  const usageMessage = selected && !usageReset.has(selected.id)
    ? [...selected.messages].reverse().find((message) =>
        message.role === "assistant" && message.usage.inputTokens !== null,
      )
    : undefined;
  const usedTokens = usageMessage?.usage.inputTokens != null
    ? usageMessage.usage.inputTokens + (usageMessage.usage.outputTokens ?? 0)
    : null;
  const contextLimit = usageMessage?.usage.contextLimit ?? model?.config.contextWindow ?? null;
  const firstSequence = selected?.messages[0]?.sequence ?? 0;

  return (
    <div className={`ai-chat-workspace${sidebarCollapsed ? " is-sidebar-collapsed" : ""}`}>
      <AiChatSidebar
        groups={groups}
        conversations={sessions}
        models={chatModels}
        selectedId={selectedId}
        activeConversationIds={new Set([
          ...Object.keys(activeTasks),
          ...(startingConversationId ? [startingConversationId] : []),
        ])}
        creatingConversation={creatingSession}
        onSelect={selectSession}
        onCreateConversation={createSession}
        onRenameConversation={renameSession}
        onDeleteConversation={deleteSession}
        onSetConversationPinned={setPinned}
        onMoveConversation={moveSession}
        onCreateGroup={createGroup}
        onRenameGroup={renameGroup}
        onDeleteGroup={deleteGroup}
        onRefresh={refreshConversations}
        onError={reportSidebarError}
      />
      <main className="ai-chat-main">
        <header className="ai-chat-main__header">
          <div>
            <h1>{selected?.title ?? "选择或新建会话"}</h1>
            <span>{model ? `${model.providerName} · ${model.displayName}` : "尚未选择模型"}</span>
          </div>
          <div className="chat-mode-switch" aria-label="对话模式">
            <button className="is-active" type="button">普通</button>
            <button type="button" disabled title="Agent 模式即将支持">Agent <small>即将支持</small></button>
          </div>
        </header>
        <section className="ai-chat-conversation" aria-live="polite">
          {selected && firstSequence > 0 && (
            <button className="ai-chat-load-earlier" type="button" onClick={() => void loadMessages(selected.id, firstSequence)}>
              加载更早消息
            </button>
          )}
          {!selected ? (
            <div className="ai-chat-empty"><Sparkles size={28} /><h2>开始一个新对话</h2><p>请从左侧会话面板新建或选择会话。</p></div>
          ) : selected.messages.length === 0 ? (
            <div className="ai-chat-empty"><Bot size={28} /><h2>有什么可以帮你？</h2><p>可上传图片、文本或代码文件，模型工具会按配置自动启用。</p></div>
          ) : (
            selected.messages.map((message) => (
              <article className={`chat-message chat-message--${message.role}`} key={message.id}>
                <div className="chat-message__role">{message.role === "user" ? "你" : "AI"}</div>
                {message.attachments.length > 0 && <div className="chat-message__attachments">{message.attachments.map((attachment) => <span key={attachment.id}><Paperclip size={12} />{attachment.fileName}</span>)}</div>}
                <div className="chat-message__content">{message.content || (message.status === "streaming" ? "正在生成回复…" : "")}</div>
                {message.status === "failed" && <small className="chat-message__status">生成失败</small>}
                {message.status === "cancelled" && <small className="chat-message__status">已停止</small>}
                <time>{dateLabel(message.createdAt)}</time>
              </article>
            ))
          )}
        </section>
        <form className="ai-chat-composer" onSubmit={send} onDragOver={(event) => event.preventDefault()} onDrop={(event) => void dropAttachments(event)}>
          {attachments.length > 0 && <div className="ai-chat-attachments">{attachments.map((attachment) => <div className="ai-chat-attachment" key={attachment.localId}>{attachment.previewUrl ? <img src={attachment.previewUrl} alt="" /> : <FileText size={18} />}<span>{attachment.file.name}</span>{attachment.uploading && <LoaderCircle size={13} />}<button type="button" onClick={() => void removeAttachment(attachment)} disabled={attachment.uploading} aria-label={`移除 ${attachment.file.name}`}><X size={14} /></button></div>)}<span className="ai-chat-attachment-size">{(attachmentBytes / 1024 / 1024).toFixed(1)} / 40 MB</span></div>}
          {notice && <p className="ai-chat-notice">{notice}</p>}
          <textarea value={input} onChange={(event) => setInput(event.target.value)} placeholder={model ? "输入消息…" : "请先配置对话模型"} disabled={isGenerating} onKeyDown={(event) => { if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit(); } }} />
          <footer>
            <div className="ai-chat-composer__tools">
              <button type="button" className="icon-button" onClick={() => fileInputRef.current?.click()} disabled={isGenerating || isUploading} aria-label="添加附件"><Paperclip size={16} /></button>
              <input ref={fileInputRef} type="file" multiple hidden accept="image/png,image/jpeg,image/webp,image/gif,text/plain,text/markdown,application/json" onChange={(event) => void changeAttachments(event)} />
              <div className="ai-chat-model">
                <button type="button" onClick={() => setModelMenuOpen((open) => !open)} disabled={isGenerating || !chatModels.length}><Sparkles size={15} />{model?.displayName ?? "选择模型"}<ChevronDown size={14} /></button>
                {modelMenuOpen && <div className="ai-chat-model__menu"><input value={modelSearch} onChange={(event) => setModelSearch(event.target.value)} placeholder="搜索模型" aria-label="搜索模型" />{groupedModels.map(([provider, candidates]) => <section key={provider}><header>{provider}</header>{candidates.map((candidate) => <button type="button" key={candidate.id} onClick={() => void selectModel(candidate.id)}>{candidate.displayName}<small>{candidate.modelId}</small>{candidate.id === model?.id && <Check size={14} />}</button>)}</section>)}{!chatModels.length && <Link to="/settings/ai/models">前往模型池配置</Link>}{chatModels.length > 0 && groupedModels.length === 0 && <p>没有匹配模型</p>}</div>}
              </div>
              {model?.config.builtInTools.map((tool) => <span className="ai-chat-tool" key={tool}>{tool === "webSearch" ? <Globe2 size={13} /> : <Code2 size={13} />}{toolLabel(tool)}</span>)}
            </div>
            <div className="ai-chat-composer__actions">
              <span className="ai-chat-context" title={usedTokens !== null && contextLimit ? `已用 ${usedTokens.toLocaleString()} / ${contextLimit.toLocaleString()} tokens` : "用量未知"}>{usedTokens !== null && contextLimit ? `${usedTokens.toLocaleString()} / ${contextLimit.toLocaleString()} · ${Math.min(100, Math.round((usedTokens / contextLimit) * 100))}%` : "用量未知"}</span>
              {isGenerating ? <button className="ai-chat-send" type="button" onClick={() => void stop()} aria-label="停止生成"><Square size={14} /></button> : <button className="ai-chat-send" type="submit" disabled={!model || isUploading || (!input.trim() && attachments.length === 0) || hasUnsupportedImage}><SendHorizontal size={16} /></button>}
            </div>
          </footer>
        </form>
      </main>
    </div>
  );
}
