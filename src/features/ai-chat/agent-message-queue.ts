import { arrayMove } from "@dnd-kit/sortable";
import { isComposerSkillInvocation } from "./composer-commands";
import { detectThreadReferences } from "./thread-references";
import type { AgentCommandPermission, ExtraBodySelection, StartAiChatGenerationRequest, TranslationProviderKind } from "../../lib/ipc/bindings";

export type QueuedMessage = {
  id: string;
  conversationId: string;
  content: string;
  modelConfigId: string | null;
  mcpPluginIds: string[];
  commandPermission?: AgentCommandPermission;
  extraBodySelections: ExtraBodySelection[];
  command?:
    | { kind: "generation"; options: Pick<StartAiChatGenerationRequest,
        "generationKind" | "webSearchEnabled" | "webSearchOptions" | "contextCompression" | "imageGenerationOptions"> }
    | { kind: "translation"; provider: TranslationProviderKind; targetLanguage: string };
  immediate: boolean;
  draft?: string | undefined;
  dragging?: boolean;
  status: "waiting" | "sending" | "held";
};
export type QueueInput = Omit<QueuedMessage, "id" | "status" | "draft" | "dragging">;
const maxQueuedMessages = 128;
const maxQueuedTextBytes = maxQueuedMessages * 64 * 1024;
const textEncoder = new TextEncoder();

export function canSteerQueuedMessage(
  item: Pick<QueuedMessage, "content" | "modelConfigId" | "command">,
  activeModelConfigId: string | null,
) {
  return !item.command && !isComposerSkillInvocation(item.content)
    && !detectThreadReferences(item.content).length
    && (item.modelConfigId === null || item.modelConfigId === activeModelConfigId);
}

export class AgentMessageQueue {
  private items: QueuedMessage[] = [];
  private readonly listeners = new Set<() => void>();
  snapshot = () => this.items;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  private publish(items: QueuedMessage[]) {
    this.items = items;
    this.listeners.forEach(listener => listener());
  }

  canStoreContent(content: string, replacing?: string) {
    const value = content.trim();
    if (!value) return false;
    let bytes = textEncoder.encode(value).length;
    for (const item of this.items) {
      if (item.id !== replacing) bytes += textEncoder.encode(item.content).length;
      if (bytes > maxQueuedTextBytes) return false;
    }
    return bytes <= maxQueuedTextBytes;
  }

  add(input: QueueInput) {
    const content = input.content.trim();
    if (!content) throw new Error("消息不能为空。");
    if (this.items.length >= maxQueuedMessages || !this.canStoreContent(content))
      throw new Error("消息队列已达容量，请先发送或移除已有消息。");
    this.publish([...this.items, { ...input, content, id: crypto.randomUUID(), status: "waiting" }]);
  }

  update(id: string, patch: Partial<Pick<QueuedMessage, "content" | "status" | "immediate" | "draft" | "dragging">>) {
    if (patch.content !== undefined && !this.canStoreContent(patch.content, id)) return;
    this.publish(this.items.map(item => item.id === id ? { ...item, ...patch } : item));
  }

  remove(id: string) {
    this.publish(this.items.filter(item => item.id !== id));
  }

  clear(conversationId: string) {
    this.publish(this.items.filter(item => item.conversationId !== conversationId));
  }

  reorder(id: string, target: string) {
    const from = this.items.findIndex(item => item.id === id);
    const to = this.items.findIndex(item => item.id === target);
    if (from < 0 || to < 0 || from === to || this.items[from]!.conversationId !== this.items[to]!.conversationId
      || this.items[from]!.status === "sending" || this.items[to]!.status === "sending") return;
    this.publish(arrayMove(this.items, from, to));
  }

  // A claim is synchronous. Stream events, a double click and React effect replay can share a turn.
  claim(conversationId: string, activeModelConfigId?: string | null) {
    const running = activeModelConfigId !== undefined;
    const rows = this.items.filter(item => item.conversationId === conversationId);
    if (rows.some(item => item.status === "sending" || item.dragging)) return;
    const priority = rows.find(item => item.immediate && item.status === "waiting" && item.draft === undefined
      && (activeModelConfigId === undefined || canSteerQueuedMessage(item, activeModelConfigId)));
    const next = priority ?? (running ? undefined : rows[0]);
    if (next?.status !== "waiting" || next.draft !== undefined) return;
    this.update(next.id, { status: "sending" });
    return next;
  }

  hold(conversationId: string) {
    this.publish(this.items.map(item => item.conversationId === conversationId && item.status === "waiting"
      ? { ...item, status: "held", immediate: false } : item));
  }
}

// Unsent composer text belongs to the current app session and follows its conversation across routes.
export const agentMessageQueue = new AgentMessageQueue();
