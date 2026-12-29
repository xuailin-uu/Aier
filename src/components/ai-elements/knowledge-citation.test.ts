import { expect, it } from "vitest";
import { knowledgeCitationNumbers } from "./knowledge-citation";

it("仅计算正文中的完整知识库证据，不占用网页编号、链接和代码里的示例", () => {
  const reply = [
    "普通 [1]、[2,3] 和 [K1]，重复 [K1]，相邻 [K12][K3]。",
    "行内 `[K4]` [K5](https://example.com) [其他 [K6]](https://example.com) \\[K7]",
    "~~~txt", "[K8]", "~~~", "流式未完成 [K9",
  ].join("\n");
  expect([...knowledgeCitationNumbers(reply)]).toEqual([1, 12, 3]);
  expect([...knowledgeCitationNumbers(reply + "]")]).toEqual([1, 12, 3, 9]);
});
