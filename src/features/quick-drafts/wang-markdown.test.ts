import { describe, expect, it } from "vitest";

import { wangEditorHtmlToMarkdown } from "./wang-markdown";

describe("wangEditor Markdown adapter", () => {
  it("preserves every native wangEditor heading level when saving rich text", () => {
    const headings = Array.from(
      { length: 5 },
      (_, index) => `<h${index + 1}>标题 ${index + 1}</h${index + 1}>`,
    ).join("");

    expect(wangEditorHtmlToMarkdown(headings)).toBe([
      "# 标题 1",
      "## 标题 2",
      "### 标题 3",
      "#### 标题 4",
      "##### 标题 5",
    ].join("\n\n"));
  });

  it("converts common rich text and GFM tables back to Markdown", () => {
    expect(wangEditorHtmlToMarkdown(
      "<h2>标题</h2><p><strong>重点</strong>与<del>删除</del></p>"
      + "<table><thead><tr><th>列</th></tr></thead><tbody><tr><td>值</td></tr></tbody></table>",
    )).toBe("## 标题\n\n**重点**与~删除~\n\n| 列 |\n| --- |\n| 值 |");
  });

  it("preserves wangEditor styled spans as valid raw HTML in Markdown", () => {
    expect(wangEditorHtmlToMarkdown(
      '<p><span style="color: rgb(225, 60, 57);">彩色文本</span></p>',
    )).toBe('<span style="color: rgb(225, 60, 57);">彩色文本</span>');
  });

  it("normalizes an empty editor document to empty Markdown", () => {
    expect(wangEditorHtmlToMarkdown("<p><br></p>")).toBe("");
  });
});
