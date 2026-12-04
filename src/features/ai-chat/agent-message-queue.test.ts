import { describe, expect, it } from "vitest";
import { AgentMessageQueue } from "./agent-message-queue";

const message = (content: string, conversationId = "a", immediate = false) => ({
  conversationId, content, immediate, mcpPluginIds: [], extraBodySelections: [],
});

describe("Agent message queue", () => {
  it("waits for completion, dispatches the edited and reordered head, and claims it only once", () => {
    const queue = new AgentMessageQueue();
    queue.add(message("first"));
    queue.add(message("second"));
    const [first, second] = queue.snapshot();
    queue.update(second!.id, { dragging: true });
    expect(queue.claim("a", false)).toBeUndefined();
    queue.reorder(second!.id, first!.id);
    queue.update(second!.id, { dragging: false });
    queue.update(second!.id, { draft: "corrected" });
    expect(queue.claim("a", false)).toBeUndefined();
    queue.update(second!.id, { content: "corrected", draft: undefined });
    expect(queue.claim("a", true)).toBeUndefined();
    expect(queue.claim("a", false)?.content).toBe("corrected");
    expect(queue.claim("a", false)).toBeUndefined();
    queue.remove(second!.id);
    expect(queue.claim("a", false)?.content).toBe("first");
  });

  it("steers a chosen item and leaves other conversations and cancelled queues independent", () => {
    const queue = new AgentMessageQueue();
    queue.add(message("later"));
    queue.add(message("other", "b"));
    queue.add(message("now", "a", true));
    const immediate = queue.claim("a", true)!;
    expect(immediate.content).toBe("now");
    queue.update(immediate.id, { immediate: false, status: "waiting" });
    expect(queue.claim("a", true)).toBeUndefined();
    queue.hold("a");
    expect(queue.claim("a", false)).toBeUndefined();
    expect(queue.claim("b", false)?.content).toBe("other");
    queue.clear("a");
    expect(queue.snapshot()).toHaveLength(1);
  });

  it("rejects excess size and capacity without losing any admitted item", () => {
    const queue = new AgentMessageQueue();
    expect(() => queue.add(message("中".repeat(22000)))).toThrow();
    for (let i = 0; i < 32; i++) queue.add(message(String(i)));
    expect(() => queue.add(message("overflow"))).toThrow();
    expect(queue.snapshot()).toHaveLength(32);
  });
});
