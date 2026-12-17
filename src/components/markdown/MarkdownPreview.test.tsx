/// <reference types="node" />

import { readFileSync } from "node:fs";
import Latex from "@ant-design/x-markdown/plugins/Latex";
import { Marked } from "marked";
import { describe, expect, it } from "vitest";

import { promptStyleXMarkdownExtensions } from "./promptMarkdownStyle";

const messageSource = readFileSync(new URL("../ai-elements/message.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("MarkdownPreview", () => {
  it("通过 XMarkdown Latex 插件渲染行内与块级公式", () => {
    const markdown = new Marked({
      extensions: Latex({ katexOptions: { output: "htmlAndMathml" } }),
    });
    const html = markdown.parse("行内公式 $E = mc^2$\n\n$$\n\\frac{1}{2}\n$$") as string;

    expect(messageSource).toContain('from "@ant-design/x-markdown";');
    expect(messageSource).toContain('from "@ant-design/x-markdown/plugins/Latex";');
    expect(html).toContain('class="katex"');
    expect(html).toContain('class="katex-display"');
    expect(html).toContain("<math");
    expect(html).not.toContain("$$");
  });

  it("renders persisted prompt colors through the sanitized preview pipeline", () => {
    const markdown = new Marked({ extensions: promptStyleXMarkdownExtensions });
    const html = markdown.parse(
      ':prompt-style[彩色文本]{color="blue" background="green"}',
    ) as string;

    expect(html).toContain("彩色文本");
    expect(html).toContain('data-prompt-style="true"');
    expect(html).toContain('data-prompt-text-color="blue"');
    expect(html).toContain('data-prompt-background-color="green"');
  });

  it("does not expose arbitrary style values", () => {
    const markdown = new Marked({ extensions: promptStyleXMarkdownExtensions });
    const html = markdown.parse(
      ':prompt-style[普通文本]{color="expression" background="url"}',
    ) as string;

    expect(html).toContain("普通文本");
    expect(html).not.toContain("data-prompt-style");
    expect(html).not.toContain("expression");
  });

  it("maps fenced Mermaid blocks to the Ant Design X chart component", () => {
    expect(messageSource).toContain('from "@ant-design/x/es/mermaid";');
    expect(messageSource).toContain('language === "mermaid"');
    expect(messageSource).toContain('streamStatus === "done"');
    expect(messageSource).toContain("<Mermaid");
  });

  it("passes the message stream state to XMarkdown", () => {
    expect(messageSource).toContain("hasNextChunk: true");
    expect(messageSource).toContain("hasNextChunk: false");
    expect(messageSource).toContain("streaming={isAnimating ? streamingEnabled : streamingComplete}");
  });

  it("hides Markdown horizontal dividers inside message content", () => {
    expect(appStyles).toMatch(
      /\.ai-element-message__response :where\(hr\) \{\s*display: none;\s*\}/,
    );
  });

  it("stretches Markdown tables to the message width", () => {
    expect(messageSource).toContain(
      'const disabledDefaultStyles: NonNullable<XMarkdownProps["disableDefaultStyles"]> = ["table"];',
    );
    expect(messageSource).toContain("disableDefaultStyles={disabledDefaultStyles}");
    expect(appStyles).toMatch(
      /\.ai-element-message__response :where\(table\) \{[\s\S]*?width: 100%;[\s\S]*?table-layout: auto;[\s\S]*?\}/,
    );
  });

  it("lets highlighted rows extend across the line number gutter", () => {
    expect(appStyles).toMatch(
      /\.ai-markdown-code__body pre \{[\s\S]*?padding: var\(--space-2\) 0 !important;[\s\S]*?\}/,
    );
  });
});
