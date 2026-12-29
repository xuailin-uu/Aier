import { arrayMove } from "@dnd-kit/sortable";
import { isComposerSkillInvocation } from "./composer-commands";
import { detectThreadReferences } from "./thread-references";
import type { AiChatReceipt, AiQueuedIntent, AgentCommandPermission, ExtraBodySelection, StartAiChatGenerationRequest, TranslationProviderKind } from "../../lib/ipc/bindings";

export type QueuedMessage = {
  id: string;
  conversationId: string;
  content: string;
  modelConfigId: string | null;
  mcpPluginIds: string[];
  commandPermission?: AgentCommandPermission;
  knowledge?: StartAiChatGenerationRequest["knowledge"];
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
  item: Pick<QueuedMessage, "content" | "modelConfigId" | "command" | "knowledge">,
  activeModelConfigId: string | null,
) {
  return !item.command && !item.knowledge && !isComposerSkillInvocation(item.content)
    && !detectThreadReferences(item.content).length
    && (item.modelConfigId === null || item.modelConfigId === activeModelConfigId);
}

// A predecessor can finish between the atomic queue read and the first
// conversation listing. Never dispatch after an unconfirmed stop or failure.
export async function checkRestoredQueue(
  rows: readonly Pick<AiQueuedIntent, "conversationId" | "status" | "predecessor">[],
  active: Record<string, { taskId: string }>,
  receipts: () => Promise<readonly Pick<AiChatReceipt, "conversationId" | "taskId" | "status">[]>,
) {
  const missing = rows.filter(row => row.status === "waiting" && row.predecessor
    && active[row.conversationId]?.taskId !== row.predecessor);
  if (!missing.length) return new Set<string>();
  const recent = await receipts().catch(() => []);
  return new Set(missing.filter(row => !recent.some(receipt => receipt.taskId === row.predecessor
    && receipt.conversationId === row.conversationId && receipt.status === "completed")).map(row => row.conversationId));
}

export class AgentMessageQueue {
  private items: QueuedMessage[] = [];
  private transferred = false;

  // Freeze claims synchronously before the first await. A late completion from
  // the old UI can no longer mutate the queue that the host has just accepted.
  transfer(active: Record<string, { taskId: string }>): AiQueuedIntent[] | null {
    if (this.transferred || this.items.some(item => item.status === "sending" || item.dragging)) return null;
    this.transferred = true;
    return this.items.map(item => {
      const command = item.command;
      return {
        id: item.id, conversationId: item.conversationId, modelConfigId: item.modelConfigId,
        predecessor: active[item.conversationId]?.taskId ?? null, content: item.content,
        mcpPluginIds: item.mcpPluginIds, extraBodySelections: item.extraBodySelections,
        commandPermission: item.commandPermission ?? "askApproval",
        ...(item.knowledge && { knowledge: item.knowledge }),
        immediate: item.immediate, draft: item.draft ?? null,
        status: item.status === "held" ? "held" : "waiting",
        command: command?.kind === "generation" ? {
          kind: "generation", generationKind: command.options.generationKind ?? "chat",
          webSearchEnabled: command.options.webSearchEnabled ?? false,
          webSearchOptions: command.options.webSearchOptions ?? null,
          contextCompression: command.options.contextCompression ?? false,
          imageGenerationOptions: command.options.imageGenerationOptions
            ? { ...command.options.imageGenerationOptions,
              count: command.options.imageGenerationOptions.count ?? 1,
              quality: command.options.imageGenerationOptions.quality ?? "auto",
              outputFormat: command.options.imageGenerationOptions.outputFormat ?? "png",
              aspectRatio: command.options.imageGenerationOptions.aspectRatio ?? null,
              imageSize: command.options.imageGenerationOptions.imageSize ?? null }
            : null,
        } : command ?? null,
      };
    });
  }

  reclaim(rows: readonly AiQueuedIntent[]) {
    this.transferred = false;
    this.publish(rows.map(({ command, draft, predecessor: _predecessor, status, ...item }) => {
      const base = { ...item, draft: draft ?? undefined, status: status === "waiting" ? "waiting" as const : "held" as const };
      if (!command) return base;
      if (command.kind === "translation") return { ...base, command };
      const { kind, ...options } = command;
      return { ...base, command: { kind, options } };
    }));
  }

  thaw() {
    this.transferred = false;
    this.publish([...this.items]);
  }
  private readonly listeners = new Set<() => void>();
  snapshot = () => this.items;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  private publish(items: QueuedMessage[]) {
    if (this.transferred) return;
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
    if (this.transferred) throw new Error("正在交接消息队列，请稍后重试。");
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
    if (this.transferred) return;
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
