import { describe, expect, it, vi } from "vitest";
import { AgentMessageQueue, checkRestoredQueue } from "./agent-message-queue";

const message = (content: string, conversationId = "a", immediate = false) => ({
  conversationId, content, immediate, modelConfigId: null, mcpPluginIds: [], extraBodySelections: [],
});

describe("Agent message queue", () => {
  it("waits for completion, dispatches the edited and reordered head, and claims it only once", () => {
    const queue = new AgentMessageQueue();
    queue.add(message("first"));
    queue.add(message("second"));
    const [first, second] = queue.snapshot();
    queue.update(second!.id, { dragging: true });
    expect(queue.claim("a")).toBeUndefined();
    queue.reorder(second!.id, first!.id);
    queue.update(second!.id, { dragging: false });
    queue.update(second!.id, { draft: "corrected" });
    expect(queue.claim("a")).toBeUndefined();
    queue.update(second!.id, { content: "corrected", draft: undefined });
    expect(queue.claim("a", "model-a")).toBeUndefined();
    expect(queue.claim("a")?.content).toBe("corrected");
    expect(queue.claim("a")).toBeUndefined();
    queue.remove(second!.id);
    expect(queue.claim("a")?.content).toBe("first");
  });

  it("steers a chosen item and leaves other conversations and cancelled queues independent", () => {
    const queue = new AgentMessageQueue();
    queue.add(message("later"));
    queue.add(message("other", "b"));
    queue.add(message("now", "a", true));
    const immediate = queue.claim("a", "model-a")!;
    expect(immediate.content).toBe("now");
    queue.update(immediate.id, { immediate: false, status: "waiting" });
    expect(queue.claim("a", "model-a")).toBeUndefined();
    queue.hold("a");
    expect(queue.claim("a")).toBeUndefined();
    expect(queue.claim("b")?.content).toBe("other");
    queue.clear("a");
    expect(queue.snapshot()).toHaveLength(1);
  });

  it("keeps the selected model and its parameters for a new turn while a different model runs", () => {
    const queue = new AgentMessageQueue();
    queue.add({ ...message("use model B", "a", true), modelConfigId: "model-b",
      extraBodySelections: [{ controlId: "model-b-control", selectedItemIds: ["model-b-item"] }] });
    queue.add({ ...message("guide model A", "a", true), modelConfigId: "model-a" });
    const onActive = queue.claim("a", "model-a");
    expect(onActive?.content).toBe("guide model A");
    queue.remove(onActive!.id);
    expect(queue.claim("a", "model-a")).toBeUndefined();
    expect(queue.claim("a")).toMatchObject({
      content: "use model B",
      modelConfigId: "model-b",
      extraBodySelections: [{ controlId: "model-b-control", selectedItemIds: ["model-b-item"] }],
    });
  });

  it("keeps slash commands out of live steering and preserves their options through edits", () => {
    const queue = new AgentMessageQueue();
    const command = { kind: "generation", options: {
      generationKind: "chat", webSearchEnabled: true, webSearchOptions: { provider: "duckDuckGo", resultLimit: 4 },
    } } as const;
    queue.add({ ...message("question", "a", true), command });
    expect(queue.claim("a", "model-a")).toBeUndefined();
    queue.update(queue.snapshot()[0]!.id, { content: "edited" });
    expect(queue.claim("a")).toMatchObject({ content: "edited", command });
  });

  it("sends a linked session as a new turn so its reference is available to the model", () => {
    const queue = new AgentMessageQueue();
    const text = "See Aier://threads/01a2a694-576e-7ff0-a5c3-1705edf412d5";
    queue.add(message(text, "a", true));
    expect(queue.claim("a", "model-a")).toBeUndefined();
    expect(queue.claim("a")?.content).toBe(text);
  });

  it("rejects excess size and capacity without losing any admitted item", () => {
    const queue = new AgentMessageQueue();
    const long = "中".repeat(24_000);
    queue.add(message(long));
    for (let i = 1; i < 128; i++) queue.add(message(String(i)));
    expect(() => queue.add(message("overflow"))).toThrow();
    expect(queue.snapshot()).toHaveLength(128);
    expect(queue.snapshot()[0]?.content).toBe(long);
    expect(queue.snapshot()[32]?.content).toBe("32");
    const replacement = queue.snapshot()[0]!;
    queue.update(replacement.id, { content: "x".repeat(128 * 64 * 1024 + 1) });
    expect(queue.snapshot()[0]?.content).toBe(long);
  });
});

describe("消息队列交接", () => {
  it("两次读取间前序任务结束时，只有同一会话和任务的已完成回执可继续", async () => {
    const pending = { conversationId: "a", predecessor: "old", status: "waiting" } as const;
    const receipt = { conversationId: "a", taskId: "old", status: "completed" } as const;
    const read = vi.fn(async () => [receipt]);
    expect(await checkRestoredQueue([pending], { a: { taskId: "old" } }, read)).toEqual(new Set());
    expect(await checkRestoredQueue([{ ...pending, status: "held" }], {}, read)).toEqual(new Set());
    expect(read).not.toHaveBeenCalled();
    expect(await checkRestoredQueue([pending], {}, read)).toEqual(new Set());
    expect(read).toHaveBeenCalledTimes(1);
    for (const other of [{ conversationId: "b" }, { taskId: "another" },
      { status: "failed" as const }, { status: "cancelled" as const }]) {
      expect(await checkRestoredQueue([pending], {}, async () => [{ ...receipt, ...other }])).toEqual(new Set(["a"]));
    }
    expect(await checkRestoredQueue([pending], {}, async () => { throw new Error("transport"); })).toEqual(new Set(["a"]));
  });

  it("先冻结派发，按原意图恢复模型、参数、未保存编辑和暂停状态", () => {
    const queue = new AgentMessageQueue();
    queue.add({
      ...message("first"), modelConfigId: "model-a", commandPermission: "fullAccess",
      mcpPluginIds: ["allowed"], extraBodySelections: [{ controlId: "temperature", selectedItemIds: ["zero"] }],
    });
    queue.add({ ...message("second"), command: { kind: "translation", provider: "baidu", targetLanguage: "zh" } });
    const [first, second] = queue.snapshot();
    queue.update(first!.id, { draft: "修改中" });
    const sent = queue.transfer({ a: { taskId: "running" } });
    expect(sent).toMatchObject([
      { id: first!.id, draft: "修改中", predecessor: "running", commandPermission: "fullAccess", modelConfigId: "model-a",
        mcpPluginIds: ["allowed"], extraBodySelections: [{ controlId: "temperature", selectedItemIds: ["zero"] }] },
      { id: second!.id, command: { kind: "translation", provider: "baidu", targetLanguage: "zh" } },
    ]);
    expect(queue.transfer({})).toBeNull();
    expect(() => queue.add(message("late"))).toThrow("正在交接");
    expect(queue.claim("a")).toBeUndefined();
    queue.remove(first!.id);
    expect(queue.snapshot()).toHaveLength(2);
    queue.reclaim([{ ...sent![1]!, status: "uncertain" }]);
    expect(queue.claim("a")).toBeUndefined();
    expect(queue.snapshot()).toMatchObject([{ id: second!.id, status: "held" }]);
    queue.update(second!.id, { status: "waiting" });
    expect(queue.claim("a")?.id).toBe(second!.id);
    expect(queue.claim("a")).toBeUndefined();
    expect(queue.transfer({})).toBeNull();
  });

  it("拖动和发送中继续保护，交接失败解冻后只派发一次", () => {
    const queue = new AgentMessageQueue();
    queue.add(message("hello"));
    const id = queue.snapshot()[0]!.id;
    queue.update(id, { dragging: true });
    expect(queue.transfer({})).toBeNull();
    queue.update(id, { dragging: false });
    expect(queue.transfer({})?.[0]?.id).toBe(id);
    queue.thaw();
    expect(queue.claim("a")?.id).toBe(id);
    expect(queue.claim("a")).toBeUndefined();
    expect(queue.transfer({})).toBeNull();
  });

  it("生图与联网搜索配置通过宿主 DTO 往返后保持原样", () => {
    const queue = new AgentMessageQueue();
    const command = { kind: "generation", options: {
      generationKind: "imageGeneration", webSearchEnabled: false, contextCompression: false, webSearchOptions: null,
      imageGenerationOptions: { quality: "high", count: 2, outputFormat: "png", imageSize: null, aspectRatio: "16:9" },
    } } as const;
    queue.add({ ...message("画图"), modelConfigId: "image-model", command });
    const snapshot = queue.transfer({});
    queue.reclaim(snapshot!);
    expect(queue.claim("a")).toMatchObject({ command, modelConfigId: "image-model" });
  });
});

it("选库问题不能当作纯文字引导，在交接、编辑和新轮次派发后仍保留原配置", () => {
  const queue = new AgentMessageQueue();
  const knowledge = { scope: { kind: "selected" as const, ids: ["books", "policy"] },
    options: { candidateCount: 10, topK: 3, rerank: false, threshold: 0 } };
  queue.add({ ...message("同时看两份资料", "a", true), knowledge });
  expect(queue.claim("a", null)).toBeUndefined();
  const saved = queue.transfer({ a: { taskId: "previous" } })!;
  expect(saved[0]?.knowledge).toEqual(knowledge);
  const next = new AgentMessageQueue();
  next.reclaim(saved);
  next.update(saved[0]!.id, { content: "比较两份资料" });
  expect(next.claim("a", null)).toBeUndefined();
  expect(next.claim("a")).toMatchObject({ content: "比较两份资料", knowledge });
});
