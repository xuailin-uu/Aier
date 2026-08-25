import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { MarkdownPreview } from "./MarkdownPreview";

describe("MarkdownPreview prompt styles", () => {
  it("renders persisted prompt colors through the sanitized preview pipeline", () => {
    const html = renderToStaticMarkup(
      <MarkdownPreview
        content={':prompt-style[彩色文本]{color="blue" background="green"}'}
        promptStyles
      />,
    );

    expect(html).toContain("彩色文本");
    expect(html).toContain('data-prompt-style="true"');
    expect(html).toContain('data-prompt-text-color="blue"');
    expect(html).toContain('data-prompt-background-color="green"');
  });

  it("does not expose arbitrary style values", () => {
    const html = renderToStaticMarkup(
      <MarkdownPreview
        content={':prompt-style[普通文本]{color="expression" background="url"}'}
        promptStyles
      />,
    );

    expect(html).toContain("普通文本");
    expect(html).not.toContain("data-prompt-style");
    expect(html).not.toContain("expression");
  });
});
