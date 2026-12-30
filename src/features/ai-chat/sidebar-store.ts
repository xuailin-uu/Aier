import { create } from "zustand";

import type { AiChatConversation, AiChatGroup, KnowledgeSelection } from "../../lib/ipc/bindings";
import { parseKnowledgePreferences } from "./knowledge-selection";
import { conversationContainerId, ungroupedContainerId } from "./sidebar-model";

const storageKey = "developer-toolbox.ai-chat-sidebar";
const schemaVersion = 1;
const maxRememberedProjects = 65; // 64 directory scopes plus the local machine.
export const projectColorOptions = [
  { value: "none", label: "默认" },
  { value: "blue", label: "蓝色" },
  { value: "cyan", label: "青色" },
  { value: "teal", label: "青绿色" },
  { value: "green", label: "绿色" },
  { value: "olive", label: "橄榄绿" },
  { value: "yellow", label: "黄色" },
  { value: "amber", label: "琥珀色" },
  { value: "rose", label: "红色" },
  { value: "pink", label: "粉色" },
  { value: "purple", label: "紫色" },
] as const;

export type AiChatProjectColor = typeof projectColorOptions[number]["value"];

export type AiChatSidebarSettings = {
  version: 1;
  collapsed: boolean;
  lastActiveConversationId: string | null;
  lastProjectConversations: Record<string, string>;
  expandedGroups: Record<string, boolean>;
  expandedDates: Record<string, boolean>;
  groupColors: Record<string, AiChatProjectColor>;
  pinnedGroups: Record<string, boolean>;
  knowledgeByConversation: Record<string, KnowledgeSelection | null>;
  conversationOrders: Record<string, string[]>;
};

type AiChatSidebarState = AiChatSidebarSettings & {
  setKnowledge: (conversationId: string, selection: KnowledgeSelection | undefined) => void;
  setCollapsed: (collapsed: boolean) => void;
  setLastActiveConversationId: (conversationId: string | null, projectId?: string | null) => void;
  setGroupExpanded: (groupId: string, expanded: boolean) => void;
  setDateExpanded: (sectionId: string, expanded: boolean) => void;
  setGroupColor: (groupId: string, color: AiChatProjectColor) => void;
  setGroupPinned: (groupId: string, pinned: boolean) => void;
  setConversationOrders: (orders: Record<string, string[]>) => void;
  reconcile: (groups: readonly AiChatGroup[], conversations: readonly AiChatConversation[]) => void;
  removeGroup: (groupId: string) => void;
  removeConversation: (conversationId: string) => void;
};

export const defaultAiChatSidebarSettings: AiChatSidebarSettings = {
  version: schemaVersion,
  collapsed: false,
  lastActiveConversationId: null,
  lastProjectConversations: {},
  expandedGroups: {},
  expandedDates: {},
  groupColors: {},
  pinnedGroups: {},
  knowledgeByConversation: {},
  conversationOrders: { [ungroupedContainerId]: [] },
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function booleanRecord(value: unknown): Record<string, boolean> {
  if (!isRecord(value)) return {};
  return Object.fromEntries(
    Object.entries(value).filter((entry): entry is [string, boolean] => typeof entry[1] === "boolean"),
  );
}

function colorRecord(value: unknown): Record<string, AiChatProjectColor> {
  if (!isRecord(value)) return {};
  return Object.fromEntries(
    Object.entries(value).filter(
      (entry): entry is [string, AiChatProjectColor] =>
        projectColorOptions.some((option) => option.value === entry[1]),
    ),
  );
}

function orderRecord(value: unknown): Record<string, string[]> {
  if (!isRecord(value)) return { [ungroupedContainerId]: [] };
  const entries = Object.entries(value).flatMap(([key, candidate]) => {
    if (!Array.isArray(candidate)) return [];
    const ids = candidate.filter((id): id is string => typeof id === "string");
    return [[key, [...new Set(ids)]] as const];
  });
  return { [ungroupedContainerId]: [], ...Object.fromEntries(entries) };
}

export function parseAiChatSidebarSettings(value: unknown): AiChatSidebarSettings {
  if (!isRecord(value) || value.version !== schemaVersion) return defaultAiChatSidebarSettings;
  return {
    version: schemaVersion,
    collapsed: typeof value.collapsed === "boolean" ? value.collapsed : false,
    lastActiveConversationId:
      typeof value.lastActiveConversationId === "string" ? value.lastActiveConversationId : null,
    lastProjectConversations: Object.fromEntries(
      Object.entries(isRecord(value.lastProjectConversations) ? value.lastProjectConversations : {})
        .filter((entry): entry is [string, string] => typeof entry[1] === "string")
        .slice(-maxRememberedProjects),
    ),
    expandedGroups: booleanRecord(value.expandedGroups),
    expandedDates: booleanRecord(value.expandedDates),
    groupColors: colorRecord(value.groupColors),
    pinnedGroups: booleanRecord(value.pinnedGroups),
    knowledgeByConversation: parseKnowledgePreferences(value.knowledgeByConversation),
    conversationOrders: orderRecord(value.conversationOrders),
  };
}

function readSettings(): AiChatSidebarSettings {
  if (typeof localStorage === "undefined") return defaultAiChatSidebarSettings;
  try {
    return parseAiChatSidebarSettings(JSON.parse(localStorage.getItem(storageKey) ?? "null") as unknown);
  } catch {
    return defaultAiChatSidebarSettings;
  }
}

function persist(settings: AiChatSidebarSettings): void {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(storageKey, JSON.stringify(settings));
  } catch {
    // 存储不可用时保留当前内存状态，不影响聊天功能。
  }
}

function settingsFromState(state: AiChatSidebarState): AiChatSidebarSettings {
  return {
    version: schemaVersion,
    collapsed: state.collapsed,
    lastActiveConversationId: state.lastActiveConversationId,
    lastProjectConversations: state.lastProjectConversations,
    expandedGroups: state.expandedGroups,
    expandedDates: state.expandedDates,
    groupColors: state.groupColors,
    pinnedGroups: state.pinnedGroups,
    knowledgeByConversation: state.knowledgeByConversation,
    conversationOrders: state.conversationOrders,
  };
}

export function reconcileAiChatSidebarSettings(
  settings: AiChatSidebarSettings,
  groups: readonly AiChatGroup[],
  conversations: readonly AiChatConversation[],
): AiChatSidebarSettings {
  const groupIds = new Set(groups.map((group) => group.id));
  const conversationById = new Map(conversations.map((conversation) => [conversation.id, conversation]));
  const filterGroupRecord = <T>(record: Record<string, T>): Record<string, T> =>
    Object.fromEntries(Object.entries(record).filter(([id]) => groupIds.has(id)));
  const conversationOrders = Object.fromEntries(
    Object.entries(settings.conversationOrders).flatMap(([containerId, order]) => {
      if (containerId !== ungroupedContainerId && !groupIds.has(containerId)) return [];
      const filtered = order.filter((id) => {
        const conversation = conversationById.get(id);
        return conversation && conversationContainerId(conversation.groupId) === containerId;
      });
      return [[containerId, filtered]];
    }),
  );
  if (!conversationOrders[ungroupedContainerId]) conversationOrders[ungroupedContainerId] = [];
  return {
    ...settings,
    lastActiveConversationId:
      settings.lastActiveConversationId && conversationById.has(settings.lastActiveConversationId)
        ? settings.lastActiveConversationId
        : null,
    lastProjectConversations: Object.fromEntries(Object.entries(settings.lastProjectConversations)
      .filter(([scope]) => scope === ungroupedContainerId || groupIds.has(scope))),
    expandedGroups: filterGroupRecord(settings.expandedGroups),
    groupColors: filterGroupRecord(settings.groupColors),
    pinnedGroups: filterGroupRecord(settings.pinnedGroups),
    conversationOrders,
  };
}

const initialSettings = readSettings();

export const useAiChatSidebarStore = create<AiChatSidebarState>((set) => {
  const update = (recipe: (settings: AiChatSidebarSettings) => AiChatSidebarSettings) => {
    set((state) => {
      const next = recipe(settingsFromState(state));
      persist(next);
      return next;
    });
  };
  return {
    ...initialSettings,
    setKnowledge: (id, selection) => update(settings => ({
      ...settings,
      knowledgeByConversation: { ...settings.knowledgeByConversation, [id]: selection ?? null },
    })),
    setCollapsed: (collapsed) => update((settings) => ({ ...settings, collapsed })),
    setLastActiveConversationId: (lastActiveConversationId, projectId) =>
      update((settings) => {
        if (!projectId || !lastActiveConversationId) return { ...settings, lastActiveConversationId };
        const recent = Object.entries(settings.lastProjectConversations).filter(([id]) => id !== projectId);
        recent.push([projectId, lastActiveConversationId]);
        return { ...settings, lastActiveConversationId, lastProjectConversations: Object.fromEntries(recent.slice(-maxRememberedProjects)) };
      }),
    setGroupExpanded: (groupId, expanded) =>
      update((settings) => ({
        ...settings,
        expandedGroups: { ...settings.expandedGroups, [groupId]: expanded },
      })),
    setDateExpanded: (sectionId, expanded) =>
      update((settings) => ({
        ...settings,
        expandedDates: { ...settings.expandedDates, [sectionId]: expanded },
      })),
    setGroupColor: (groupId, color) =>
      update((settings) => ({
        ...settings,
        groupColors: { ...settings.groupColors, [groupId]: color },
      })),
    setGroupPinned: (groupId, pinned) =>
      update((settings) => ({
        ...settings,
        pinnedGroups: { ...settings.pinnedGroups, [groupId]: pinned },
      })),
    setConversationOrders: (conversationOrders) =>
      update((settings) => ({ ...settings, conversationOrders })),
    reconcile: (groups, conversations) =>
      update((settings) => reconcileAiChatSidebarSettings(settings, groups, conversations)),
    removeGroup: (groupId) =>
      update((settings) => {
        const lastProjectConversations = { ...settings.lastProjectConversations };
        delete lastProjectConversations[groupId];
        const expandedGroups = { ...settings.expandedGroups };
        const groupColors = { ...settings.groupColors };
        const pinnedGroups = { ...settings.pinnedGroups };
        const conversationOrders = { ...settings.conversationOrders };
        delete expandedGroups[groupId];
        delete groupColors[groupId];
        delete pinnedGroups[groupId];
        delete conversationOrders[groupId];
        return { ...settings, lastProjectConversations, expandedGroups, groupColors, pinnedGroups, conversationOrders };
      }),
    removeConversation: (conversationId) =>
      update((settings) => ({
        ...settings,
        knowledgeByConversation: Object.fromEntries(Object.entries(settings.knowledgeByConversation)
          .filter(([id]) => id !== conversationId)),
        lastActiveConversationId:
          settings.lastActiveConversationId === conversationId
            ? null
            : settings.lastActiveConversationId,
        lastProjectConversations: Object.fromEntries(Object.entries(settings.lastProjectConversations).filter(([, id]) => id !== conversationId)),
        conversationOrders: Object.fromEntries(
          Object.entries(settings.conversationOrders).map(([key, ids]) => [
            key,
            ids.filter((id) => id !== conversationId),
          ]),
        ),
      })),
  };
});
