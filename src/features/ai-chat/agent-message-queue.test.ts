import { describe, expect, it } from "vitest";
import { AgentMessageQueue } from "./agent-message-queue";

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
