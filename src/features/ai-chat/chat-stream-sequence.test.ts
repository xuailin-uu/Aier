import { expect, it } from "vitest";
import { ChatStreamSequence } from "./chat-stream-sequence";

it("两次 E7 完成和迟到的 E6 运行只交付一次终态", () => {
  const stream = new ChatStreamSequence();
  stream.accept("task", 6, true);
  const delivered = [7, 7, 6].filter(sequence => {
    if (stream.accept("task", sequence, false) !== "deliver") return false;
    stream.finish("task");
    return true;
  });
  expect(delivered).toEqual([7]);
});

it("发现缺口只请求一次重订阅，丢弃水位之前的帧和迟到的终态", () => {
  const stream = new ChatStreamSequence();
  expect(stream.accept("A", 1, true)).toBe("deliver");
  expect(stream.accept("B", 4, true)).toBe("deliver");
  expect(stream.accept("A", 3, false)).toBe("resubscribe");
  expect(stream.accept("A", 2, false)).toBe("ignore");
  expect(stream.accept("B", 5, false)).toBe("deliver");
  expect(stream.accept("A", 8, true)).toBe("deliver");
  expect(stream.accept("A", 7, false)).toBe("ignore");
  expect(stream.accept("A", 9, false)).toBe("deliver");
  expect(stream.accept("A", 9, false)).toBe("ignore");
  stream.finish("A");
  expect(stream.accept("A", 10, false)).toBe("ignore");
});
