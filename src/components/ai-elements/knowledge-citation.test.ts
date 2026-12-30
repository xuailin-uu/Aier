import { Marked } from "marked";
import { expect, it } from "vitest";
import { knowledgeCitationNumbers, knowledgeCitationExtension, positionKnowledgeCitations } from "./knowledge-citation";

it("仅计算正文中的完整知识库证据，不占用网页编号、链接和代码里的示例", () => {
  const reply = [
    "普通 [1]、[2,3] 和 [K1]，重复 [K1]，相邻 [K12][K3]。",
    "行内 `[K4]` [K5](https://example.com) [其他 [K6]](https://example.com) \\[K7]",
    "~~~txt", "[K8]", "~~~", "流式未完成 [K9",
  ].join("\n");
  expect([...knowledgeCitationNumbers(reply)]).toEqual([1, 12, 3]);
  expect([...knowledgeCitationNumbers(reply + "]")]).toEqual([1, 12, 3, 9]);
});

it("仅将句首证据移动到对应语句右侧，保留并列编号、行内代码、链接和句尾引用", () => {
  const parser = new Marked({ extensions: [knowledgeCitationExtension], walkTokens: positionKnowledgeCitations });
  const html = parser.parse("[K1][K2]**启动**。 [K3]查看 `[K4]` 状态！保留[K5]。\n\n- [K6]列表\n- [K7](https://example.com)");
  const cite = (i: number) => '<a href="#knowledge-number">[K' + i + ']</a>';
  expect(html).toContain("<strong>启动</strong>。" + cite(1) + cite(2) + " 查看 <code>[K4]</code> 状态！" + cite(3));
  expect(html).toContain("保留" + cite(5) + "。");
  expect(html).toContain("列表" + cite(6));
  expect(html).toContain('href="https://example.com">K7</a>');
});
