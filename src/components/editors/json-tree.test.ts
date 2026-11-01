import { expect, it } from "vitest";
import { jsonTreeNodes } from "./json-tree";
import type { DataNode } from "antd/es/tree";

it("keeps deeply nested, wide and very long JSON fields within the tree preview budget", () => {
  let nested: unknown = { ["key".repeat(100000)]: "value".repeat(100000) };
  for (let index = 0; index < 1000; index++) nested = { child: nested };
  const result = jsonTreeNodes({ nested, wide: Array.from({ length: 10000 }, (_, index) => index), ["large".repeat(100000)]: "body".repeat(100000) });
  const pending = [...result]; const keys = new Set(); let count = 0;
  while (pending.length) {
    const node = pending.pop()!; count++;
    expect(keys.has(node.key)).toBe(false); keys.add(node.key);
    expect(String(node.key).length).toBeLessThan(30);
    expect(String(node.title).length).toBeLessThan(500);
    pending.push(...(node.children ?? []));
  }
  expect(count).toBeLessThanOrEqual(1501);
  const leaf: DataNode = jsonTreeNodes("x".repeat(1000000))[0]!;
  expect(String(leaf.title).length).toBeLessThan(300);
});
