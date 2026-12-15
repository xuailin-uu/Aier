import type { AiChatConversation, AiChatGroup, AiModel } from "../../lib/ipc/bindings";

export const ungroupedContainerId = "__ungrouped__";
const conversationBatchSize = 5;

export function conversationBatch(
  items: AiChatConversation[],
  selectedId: string | null,
  limit = conversationBatchSize,
) {
  // 恢复会话或退出搜索时，当前会话可能在尚未展开的批次里。
  const selectedIndex = selectedId ? items.findIndex((item) => item.id === selectedId) : -1;
  const selectedLimit = Math.ceil((selectedIndex + 1) / conversationBatchSize) * conversationBatchSize;
  const visibleCount = Math.max(limit, selectedLimit);
  return {
    visible: items.slice(0, visibleCount),
    nextLimit: items.length > visibleCount ? visibleCount + conversationBatchSize : null,
  };
}

export type ConversationContainerId = string;

export type ConversationDateSection = {
  id: string;
  label: string;
  defaultExpanded: boolean;
  sessions: AiChatConversation[];
};

function localDayOrdinal(value: Date): number {
  return Math.floor(Date.UTC(value.getFullYear(), value.getMonth(), value.getDate()) / 86_400_000);
}

function updatedDescending(left: AiChatConversation, right: AiChatConversation): number {
  return right.updatedAt.localeCompare(left.updatedAt) || left.id.localeCompare(right.id);
}

export function conversationContainerId(groupId: string | null): ConversationContainerId {
  return groupId ?? ungroupedContainerId;
}

export function restoreConversationId(
  conversations: readonly AiChatConversation[],
  lastActiveConversationId: string | null,
): string | null {
  if (
    lastActiveConversationId &&
    conversations.some((conversation) => conversation.id === lastActiveConversationId)
  ) {
    return lastActiveConversationId;
  }
  return conversations.slice().sort(updatedDescending)[0]?.id ?? null;
}

export function reconcileConversationOrder(
  order: readonly string[] | undefined,
  conversations: readonly AiChatConversation[],
): string[] {
  const ids = new Set(conversations.map((conversation) => conversation.id));
  const known = (order ?? []).filter((id, index, values) => ids.has(id) && values.indexOf(id) === index);
  const knownIds = new Set(known);
  const newIds = conversations
    .filter((conversation) => !knownIds.has(conversation.id))
    .sort(updatedDescending)
    .map((conversation) => conversation.id);
  return [...newIds, ...known];
}

export function orderConversations(
  conversations: readonly AiChatConversation[],
  order: readonly string[] | undefined,
): AiChatConversation[] {
  const byId = new Map(conversations.map((conversation) => [conversation.id, conversation]));
  return reconcileConversationOrder(order, conversations).flatMap((id) => {
    const conversation = byId.get(id);
    return conversation ? [conversation] : [];
  });
}

export function groupConversationDates(
  conversations: readonly AiChatConversation[],
  now: Date,
): ConversationDateSection[] {
  const nowOrdinal = localDayOrdinal(now);
  const currentYear = now.getFullYear();
  const sections = new Map<string, ConversationDateSection>();
  const append = (id: string, label: string, defaultExpanded: boolean, session: AiChatConversation) => {
    const current = sections.get(id);
    if (current) current.sessions.push(session);
    else sections.set(id, { id, label, defaultExpanded, sessions: [session] });
  };

  for (const session of conversations) {
    const value = new Date(session.updatedAt);
    if (Number.isNaN(value.getTime())) {
      append("date:unknown", "日期未知", false, session);
      continue;
    }
    const age = nowOrdinal - localDayOrdinal(value);
    if (age <= 0) {
      append("date:today", "今天", true, session);
    } else if (age <= 3) {
      append("date:three-days", "近三天", true, session);
    } else if (age <= 7) {
      append("date:week", "近一周", true, session);
    } else if (value.getFullYear() === currentYear) {
      const month = value.getMonth() + 1;
      append(`date:month:${currentYear}-${month}`, `${month} 月`, false, session);
    } else {
      append(`date:year:${value.getFullYear()}`, `${value.getFullYear()} 年`, false, session);
    }
  }
  const rank = (section: ConversationDateSection): [number, number] => {
    if (section.id === "date:today") return [0, 0];
    if (section.id === "date:three-days") return [1, 0];
    if (section.id === "date:week") return [2, 0];
    if (section.id.startsWith("date:month:")) {
      const month = Number(section.id.split("-").at(-1) ?? 0);
      return [3, -month];
    }
    if (section.id.startsWith("date:year:")) {
      const year = Number(section.id.slice("date:year:".length));
      return [4, -year];
    }
    return [5, 0];
  };
  return [...sections.values()].sort((left, right) => {
    const leftRank = rank(left);
    const rightRank = rank(right);
    return leftRank[0] - rightRank[0] || leftRank[1] - rightRank[1];
  });
}

export function sortConversationGroups(
  groups: readonly AiChatGroup[],
  pinnedGroupIds: ReadonlySet<string>,
): AiChatGroup[] {
  const stable = (left: AiChatGroup, right: AiChatGroup) =>
    left.sortOrder - right.sortOrder ||
    left.createdAt.localeCompare(right.createdAt) ||
    left.id.localeCompare(right.id);
  return [
    ...groups.filter((group) => pinnedGroupIds.has(group.id)).sort(stable),
    ...groups.filter((group) => !pinnedGroupIds.has(group.id)).sort(stable),
  ];
}

export function localConversationMatches(
  conversation: AiChatConversation,
  query: string,
  groups: ReadonlyMap<string, AiChatGroup>,
  models: ReadonlyMap<string, AiModel>,
): boolean {
  const normalized = query.trim().toLocaleLowerCase();
  if (!normalized) return true;
  const group = conversation.groupId ? groups.get(conversation.groupId) : undefined;
  const model = conversation.modelConfigId ? models.get(conversation.modelConfigId) : undefined;
  return [
    conversation.title,
    group?.name ?? "按日期归档",
    model?.providerName ?? "",
    model?.displayName ?? "",
    model?.modelId ?? "",
  ].some((value) => value.toLocaleLowerCase().includes(normalized));
}

export function moveConversationInOrders(
  orders: Readonly<Record<string, readonly string[]>>,
  conversationId: string,
  sourceContainerId: ConversationContainerId,
  targetContainerId: ConversationContainerId,
  targetConversationId: string | null,
  sourceConversations: readonly AiChatConversation[],
  targetConversations: readonly AiChatConversation[],
  targetPosition: "before" | "after" = "before",
): Record<string, string[]> {
  const next = Object.fromEntries(
    Object.entries(orders).map(([key, value]) => [key, [...value]]),
  );
  const sourceOrder = reconcileConversationOrder(orders[sourceContainerId], sourceConversations)
    .filter((id) => id !== conversationId);
  const targetBase = sourceContainerId === targetContainerId
    ? sourceOrder
    : reconcileConversationOrder(orders[targetContainerId], targetConversations)
      .filter((id) => id !== conversationId);
  const targetIndex = targetConversationId ? targetBase.indexOf(targetConversationId) : -1;
  const insertionIndex = targetIndex >= 0
    ? targetIndex + (targetPosition === "after" ? 1 : 0)
    : 0;
  targetBase.splice(insertionIndex, 0, conversationId);
  next[targetContainerId] = targetBase;
  if (sourceContainerId !== targetContainerId) next[sourceContainerId] = sourceOrder;
  return next;
}
