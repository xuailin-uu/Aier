import { describe, expect, it } from "vitest";
import { useAiChatSidebarStore } from "./sidebar-store";
import { parseKnowledgePreferences, knowledgeConfigError, removeKnowledgeBase, toggleKnowledgeBase } from "./knowledge-selection";

describe("聊天知识库范围和配置", () => {
  it("显式全库、移除、取消最后一项与逐个选满的语义不同", () => {
    const all = { scope: { kind: "all" as const }, options: { threshold: 0, rerank: false } };
    const catalog = ["first", "second"];
    const one = toggleKnowledgeBase(all, "first", catalog);
    expect(one).toEqual({ scope: { kind: "selected", ids: ["second"] }, options: all.options });
    const two = toggleKnowledgeBase(one, "first", catalog);
    expect(two).toEqual({ scope: { kind: "selected", ids: ["second", "first"] }, options: all.options });
    expect(removeKnowledgeBase(one!, "second")).toBeUndefined();
    expect(removeKnowledgeBase(all)).toBeUndefined();
    expect(toggleKnowledgeBase(undefined, "second", catalog)).toEqual({ scope: { kind: "selected", ids: ["second"] }, options: {} });
  });
  it("修改选库不改变已发送消息，也不丢弃未知或已删除的库 ID", () => {
    const selection = { scope: { kind: "selected" as const, ids: ["removed"] }, options: { topK: 1 } };
    expect(toggleKnowledgeBase(selection, "current", ["current"])?.scope).toEqual({ kind: "selected", ids: ["removed", "current"] });
    expect(selection.scope.ids).toEqual(["removed"]);
  });
  it("校验显式参数冲突，保留未配置、关闭、零值与边界值", () => {
    expect(knowledgeConfigError({})).toBeNull();
    expect(knowledgeConfigError({ threshold: 0, vectorWeight: 0, neighborCount: 0, rerank: false, deduplicate: false })).toBeNull();
    expect(knowledgeConfigError({ candidateCount: 1 })).toBeNull();
    expect(knowledgeConfigError({ topK: 25 })).toBeNull();
    expect(knowledgeConfigError({ topK: 5, candidateCount: 4 })).toContain("Top K");
    expect(knowledgeConfigError({ rerank: true, topK: 5, rerankCount: 4, candidateCount: 6 })).toBeNull();
    expect(knowledgeConfigError({ rerank: true, rerankCount: 7, candidateCount: 6 })).toContain("重排");
    expect(knowledgeConfigError({ rerank: false, rerankCount: 7, candidateCount: 6 })).toBeNull();
    for (const topK of [-1, 0, 1.1, Number.NaN, 4294967296]) expect(knowledgeConfigError({ topK })).toBeTruthy();
    expect(knowledgeConfigError({ vectorWeight: 1 })).toBeNull();
    expect(knowledgeConfigError({ vectorWeight: 1.5 })).toBeTruthy();
  });
});

it("仅恢复有效的会话选库和显式撤销，保留零、false 和未设置字段", () => {
  const all = { scope: { kind: "all" }, options: { threshold: 0, rerank: false } };
  const selected = { scope: { kind: "selected", ids: ["b"] }, options: {} };
  expect(parseKnowledgePreferences({
    a: all, b: selected, c: null, d: { ...all, options: { topK: 0 } },
    e: { ...all, options: { unknown: true } }, f: { ...all, scope: { kind: "selected", ids: [] } },
  })).toEqual({ a: all, b: selected, c: null });
});

it("会话撤掉知识库后显式记为关闭，删除时只清理对应会话", () => {
  const store = useAiChatSidebarStore;
  const all = { scope: { kind: "all" as const }, options: {} };
  store.getState().setKnowledge("one", all);
  store.getState().setKnowledge("two", all);
  store.getState().setKnowledge("one", undefined);
  expect(store.getState().knowledgeByConversation).toEqual({ one: null, two: all });
  store.getState().removeConversation("one");
  expect(store.getState().knowledgeByConversation).toEqual({ two: all });
  store.getState().removeConversation("two");
});
