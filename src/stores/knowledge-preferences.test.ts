import { describe, expect, it } from "vitest";
import { parseKnowledgePins } from "./knowledge-preferences";

const id = "d0a013c5-dd7d-4967-8c17-645bf28b759a";
describe("知识库置顶偏好", () => {
  it("读取合法版本并拒绝未知字段、重复、非法 ID 与超限数据", () => {
    expect(parseKnowledgePins({ version: 1, pinnedIds: [id] })).toEqual([id]);
    for (const value of [null, { version: 2, pinnedIds: [id] }, { version: 1, pinnedIds: [id], extra: true },
      { version: 1, pinnedIds: [id, id] }, { version: 1, pinnedIds: ["../bad"] }, { version: 1, pinnedIds: Array(257).fill(id) }]) {
      expect(parseKnowledgePins(value)).toEqual([]);
    }
  });
});
