import { arrayMove } from "@dnd-kit/sortable";
import { isComposerSkillInvocation } from "./composer-commands";
import type { AgentCommandPermission, ExtraBodySelection } from "../../lib/ipc/bindings";

export type QueuedMessage = {
  id: string;
  conversationId: string;
  content: string;
  modelConfigId: string | null;
  mcpPluginIds: string[];
  commandPermission?: AgentCommandPermission;
  extraBodySelections: ExtraBodySelection[];
  immediate: boolean;
  draft?: string | undefined;
  dragging?: boolean;
  status: "waiting" | "sending" | "held";
};
export type QueueInput = Omit<QueuedMessage, "id" | "status" | "draft" | "dragging">;
export const maxFollowupBytes = 64 * 1024;

export function canSteerQueuedMessage(
  item: Pick<QueuedMessage, "content" | "modelConfigId">,
  activeModelConfigId: string | null,
) {
  return !isComposerSkillInvocation(item.content)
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

  add(input: QueueInput) {
    if (!input.content.trim() || new TextEncoder().encode(input.content).length > maxFollowupBytes)
      throw new Error("消息不能为空，最多支持 64 KB 文本。");
    if (this.items.length >= 128 || this.items.filter(item => item.conversationId === input.conversationId).length >= 32)
      throw new Error("消息队列已满，请先发送或移除已有消息。");
    this.publish([...this.items, { ...input, content: input.content.trim(), id: crypto.randomUUID(), status: "waiting" }]);
  }

  update(id: string, patch: Partial<Pick<QueuedMessage, "content" | "status" | "immediate" | "draft" | "dragging">>) {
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
