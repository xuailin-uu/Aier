import { expect, it } from "vitest";
import { ChatStreamSequence } from "./chat-stream-sequence";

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
