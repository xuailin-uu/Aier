/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { isRenderableImageUrl } from "./markdown-image-url";

const messageSource = readFileSync(new URL("../ai-elements/message.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("isRenderableImageUrl", () => {
  it("识别带扩展名、查询参数和片段的远程图片", () => {
    expect(isRenderableImageUrl("https://example.com/photo.webp?width=1200#preview")).toBe(true);
    expect(isRenderableImageUrl("https://example.com/render?id=1&format=image%2Fpng")).toBe(true);
  });

  it("不把普通网页、相对路径和非 HTTP 地址当作远程图片", () => {
    expect(isRenderableImageUrl("https://example.com/article?id=1")).toBe(false);
    expect(isRenderableImageUrl("/local/photo.png")).toBe(false);
    expect(isRenderableImageUrl("javascript:alert(1).png")).toBe(false);
  });

  it("将图片链接交给图片渲染器并限制为响应式尺寸", () => {
    expect(messageSource).toContain("a: MarkdownLink");
    expect(messageSource).toContain("img: MarkdownImage");
    expect(appStyles).toMatch(
      /\.ai-element-message__response :where\(\.ai-markdown-image, \.ai-markdown-linked-image > img\) \{[^}]*max-width: 100%;[^}]*height: auto;[^}]*object-fit: contain;/s,
    );
  });
});
