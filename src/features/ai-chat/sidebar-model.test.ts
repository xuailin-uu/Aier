import { describe, expect, it } from "vitest";

import type { AiChatConversation, AiChatGroup } from "../../lib/ipc/bindings";
import {
  conversationBatch,
  conversationContainerId,
  groupConversationDates,
  moveConversationInOrders,
  orderConversations,
  restoreConversationId,
  sortConversationGroups,
  ungroupedContainerId,
} from "./sidebar-model";
import {
  defaultAiChatSidebarSettings,
  parseAiChatSidebarSettings,
  reconcileAiChatSidebarSettings,
  useAiChatSidebarStore,
} from "./sidebar-store";

function conversation(
  id: string,
  updatedAt: string,
  groupId: string | null = null,
): AiChatConversation {
  return {
    id,
    groupId,
    title: id,
    modelConfigId: null,
    agentMode: false,
    isPinned: false,
    messageCount: 0,
    createdAt: updatedAt,
    updatedAt,
  };
}

function group(id: string, sortOrder: number): AiChatGroup {
  return {
    id,
    name: id,
    projectDirectory: null,
    sortOrder,
    createdAt: `2026-01-0${sortOrder + 1}T00:00:00Z`,
    updatedAt: `2026-01-0${sortOrder + 1}T00:00:00Z`,
  };
}

describe("AI 会话侧栏模型", () => {
  const sessions = Array.from({ length: 12 }, (_, i) => conversation(String(i + 1), "2026-01-01T00:00:00Z"));

  it.each([0, 4, 5])("有 %i 条时全部显示且无需展开", (count) => {
    const items = sessions.slice(0, count);
    expect(conversationBatch(items, null)).toEqual({ visible: items, nextLimit: null });
  });

  it("每次按已有顺序追加五条，整批和不足五条的末批均结束", () => {
    const first = conversationBatch(sessions, "other-group");
    expect(first).toEqual({ visible: sessions.slice(0, 5), nextLimit: 10 });
    const second = conversationBatch(sessions, null, first.nextLimit ?? undefined);
    expect(second).toEqual({ visible: sessions.slice(0, 10), nextLimit: 15 });
    expect(conversationBatch(sessions, null, second.nextLimit ?? undefined)).toEqual({
      visible: sessions, nextLimit: null,
    });
    expect(conversationBatch(sessions.slice(0, 10), null, 10).nextLimit).toBeNull();
  });

  it("显示至选中会话所在批次，保留手动展开的范围", () => {
    expect(conversationBatch(sessions, "5").visible).toHaveLength(5);
    expect(conversationBatch(sessions, "6")).toEqual({ visible: sessions.slice(0, 10), nextLimit: 15 });
    expect(conversationBatch(sessions, "12")).toEqual({ visible: sessions, nextLimit: null });
    expect(conversationBatch(sessions, "1", 10).visible).toHaveLength(10);
  });

  it("分别记住每个项目最后打开的会话，并在删除后清除", () => {
    const store = useAiChatSidebarStore.getState();
    store.setLastActiveConversationId("one", "p1");
    store.setLastActiveConversationId("two", "p2");
    store.setLastActiveConversationId("three", "p1");
    expect(useAiChatSidebarStore.getState().lastProjectConversations).toMatchObject({ p1: "three", p2: "two" });
    store.removeConversation("three");
    store.removeGroup("p2");
    expect(useAiChatSidebarStore.getState().lastProjectConversations).toEqual({});
  });

  it("恢复仍存在的最后会话，否则选择真正最近会话", () => {
    const values = [
      conversation("pinned-old", "2026-01-01T00:00:00Z"),
      conversation("recent", "2026-02-01T00:00:00Z"),
    ];
    expect(restoreConversationId(values, "pinned-old")).toBe("pinned-old");
    expect(restoreConversationId(values, "missing")).toBe("recent");
  });

  it("按互斥自然日区间生成日期分组", () => {
    const sections = groupConversationDates(
      [
        conversation("year", "2025-12-01T08:00:00+08:00"),
        conversation("month", "2026-08-01T08:00:00+08:00"),
        conversation("week", "2026-08-13T08:00:00+08:00"),
        conversation("three", "2026-08-17T08:00:00+08:00"),
        conversation("today", "2026-08-20T08:00:00+08:00"),
      ],
      new Date("2026-08-20T12:00:00+08:00"),
    );
    expect(sections.map((section) => [section.label, section.sessions.length])).toEqual([
      ["今天", 1],
      ["近三天", 1],
      ["近一周", 1],
      ["8 月", 1],
      ["2025 年", 1],
    ]);
  });

  it("保持自定义会话顺序并把新会话放在最前", () => {
    const values = [
      conversation("a", "2026-01-01T00:00:00Z"),
      conversation("b", "2026-01-02T00:00:00Z"),
      conversation("new", "2026-01-03T00:00:00Z"),
    ];
    expect(orderConversations(values, ["a", "b"]).map((item) => item.id)).toEqual([
      "new",
      "a",
      "b",
    ]);
  });

  it("置顶项目领先且各区保持既有稳定顺序", () => {
    const groups = [group("a", 0), group("b", 1), group("c", 2)];
    expect(sortConversationGroups(groups, new Set(["c", "b"])).map((item) => item.id)).toEqual([
      "b",
      "c",
      "a",
    ]);
  });

  it("同组和跨组拖拽都生成无重复顺序", () => {
    const a = conversation("a", "2026-01-01T00:00:00Z", "g1");
    const b = conversation("b", "2026-01-02T00:00:00Z", "g1");
    const c = conversation("c", "2026-01-03T00:00:00Z", "g2");
    const same = moveConversationInOrders(
      { g1: ["a", "b"] },
      "b",
      "g1",
      "g1",
      "a",
      [a, b],
      [a, b],
    );
    expect(same.g1).toEqual(["b", "a"]);
    const downward = moveConversationInOrders(
      { g1: ["a", "b"] },
      "a",
      "g1",
      "g1",
      "b",
      [a, b],
      [a, b],
      "after",
    );
    expect(downward.g1).toEqual(["b", "a"]);
    const moved = moveConversationInOrders(
      { g1: ["a", "b"], g2: ["c"] },
      "b",
      "g1",
      "g2",
      "c",
      [a, b],
      [c],
    );
    expect(moved).toMatchObject({ g1: ["a"], g2: ["b", "c"] });
  });

  it("解析和清理本机持久化状态中的失效 ID", () => {
    const parsed = parseAiChatSidebarSettings({
      ...defaultAiChatSidebarSettings,
      version: 1,
      lastActiveConversationId: "missing",
      lastProjectConversations: { [ungroupedContainerId]: "older-page", g1: "a", removed: "b" },
      groupColors: { g1: "blue", missing: "invalid" },
      conversationOrders: { g1: ["a", "a", "missing"], missing: ["a"] },
    });
    const cleaned = reconcileAiChatSidebarSettings(
      parsed,
      [group("g1", 0)],
      [conversation("a", "2026-01-01T00:00:00Z", "g1")],
    );
    expect(cleaned.lastActiveConversationId).toBeNull();
    expect(cleaned.lastProjectConversations).toEqual({ [ungroupedContainerId]: "older-page", g1: "a" });
    expect(cleaned.groupColors).toEqual({ g1: "blue" });
    expect(cleaned.conversationOrders).toEqual({
      [ungroupedContainerId]: [],
      g1: ["a"],
    });
    expect(conversationContainerId(null)).toBe(ungroupedContainerId);
  });

  it("切换分组颜色时立即替换同一分组的颜色状态", () => {
    const previous = useAiChatSidebarStore.getState().groupColors;
    try {
      useAiChatSidebarStore.getState().setGroupColor("g1", "blue");
      expect(useAiChatSidebarStore.getState().groupColors.g1).toBe("blue");
      useAiChatSidebarStore.getState().setGroupColor("g1", "rose");
      expect(useAiChatSidebarStore.getState().groupColors.g1).toBe("rose");
    } finally {
      useAiChatSidebarStore.setState({ groupColors: previous });
    }
  });

  it("从原有版本的侧栏设置恢复新旧项目颜色", () => {
    const groupColors = {
      default: "none",
      blue: "blue",
      cyan: "cyan",
      teal: "teal",
      green: "green",
      olive: "olive",
      yellow: "yellow",
      amber: "amber",
      red: "rose",
      pink: "pink",
      purple: "purple",
    };
    const stored = JSON.stringify({
      version: 1,
      groupColors: { ...groupColors, invalid: "#334F91" },
    });

    expect(parseAiChatSidebarSettings(JSON.parse(stored)).groupColors).toEqual(groupColors);
  });
});
