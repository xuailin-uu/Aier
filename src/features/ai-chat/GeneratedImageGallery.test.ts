/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { shouldShowGeneratedImageThumbnails } from "./GeneratedImageGallery";

const attachmentsSource = readFileSync(
  new URL("../../components/ai-elements/attachments.tsx", import.meta.url),
  "utf8",
);
const gallerySource = readFileSync(new URL("./GeneratedImageGallery.tsx", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("生成图片画廊", () => {
  it("按生成阶段和图片数量决定是否展示缩略图栏", () => {
    expect(shouldShowGeneratedImageThumbnails(0, true)).toBe(false);
    expect(shouldShowGeneratedImageThumbnails(1, true)).toBe(true);
    expect(shouldShowGeneratedImageThumbnails(1, false)).toBe(false);
    expect(shouldShowGeneratedImageThumbnails(2, false)).toBe(true);
    expect(shouldShowGeneratedImageThumbnails(4, false)).toBe(true);
  });

  it("只在主图保留一个加载动画且缩略图没有遮罩层", () => {
    expect(gallerySource.match(/<AgentActivityIcon name="image-generation" playing \/>/g)).toHaveLength(1);
    expect(gallerySource).toContain('<img draggable={false} alt="" src={resource.url} />');
    expect(gallerySource).toContain("fileDrag(attachment.fileName, () => storedFile(attachment.id))");
    expect(gallerySource).toContain('aria-pressed={selected}');
    expect(gallerySource).not.toContain("ai-chat-generated-gallery__selected");
  });

  it("生图动画在同一关键帧声明位置和步进，静止片段不扫过中间帧", () => {
    const css = readFileSync(new URL("./agent-activity.css", import.meta.url), "utf8");
    const [, keyframes = ""] = css.split("@keyframes ai-chat-image-generation-frames");
    const stops = [...keyframes.matchAll(/(?:^|\n)\s*[\d., %]+\s*\{([^{}]+)\}/g)].map(([, body = ""]) => body);
    expect(stops).toHaveLength(10);
    expect(stops.every(body => body.includes("mask-position:"))).toBe(true);
    expect(stops.filter(body => body.includes("animation-timing-function: step-end;"))).toHaveLength(6);
    expect(stops.filter(body => /animation-timing-function: steps\(4[45], jump-none\);/.test(body))).toHaveLength(4);
  });

  it("只在主图右下角显示带可访问名称的保存按钮", () => {
    const main = gallerySource.slice(
      gallerySource.indexOf('className="ai-chat-generated-gallery__main"'),
      gallerySource.indexOf("{showThumbnails && ("),
    );
    expect(main).toContain('tooltip="保存原图"');
    expect(main).toContain('disabled={saveImage.isPending}');
    expect(main).toContain('saveImage.mutate(selectedImage.attachment.id)');
    expect(main).not.toContain(">保存原图<");
    expect(appCss).toMatch(/\.ai-chat-generated-gallery__main > \.ai-chat-generated-gallery__save\s*\{[^}]*inset-inline-end:[^}]*inset-block-end:/s);
  });

  it("使用透明黑色遮罩弱化未选中的缩略图", () => {
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__thumbnail::after\s*\{[^}]*background:\s*var\(--overlay\);[^}]*content:\s*"";/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__thumbnail\[aria-pressed="true"\]::after\s*\{[^}]*opacity:\s*0;/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery\s*\{[^}]*--ai-chat-generated-thumbnail-selected-border:\s*#eaeef2;/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__thumbnail\[aria-pressed="true"\]\s*\{[^}]*border:\s*1px solid var\(--ai-chat-generated-thumbnail-selected-border\);/s,
    );
    expect(appCss).not.toMatch(
      /\.ai-chat-generated-gallery__thumbnail\[aria-pressed="true"\]\s*\{[^}]*var\(--primary\)/s,
    );
  });

  it("将主图增大到 17.5rem 并保持四张缩略图栏与主图等高", () => {
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery\s*\{[^}]*--ai-chat-generated-image-size:\s*17\.5rem;[^}]*--ai-chat-generated-thumbnail-size:\s*4rem;[^}]*width:\s*min\(var\(--ai-chat-generated-image-size\),\s*100%\);/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery--with-thumbnails\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*var\(--ai-chat-generated-image-size\)\)\s*var\(--ai-chat-generated-thumbnail-size\);/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__thumbnails\s*\{[^}]*height:\s*var\(--ai-chat-generated-image-size\);[^}]*grid-template-rows:\s*repeat\(4,\s*var\(--ai-chat-generated-thumbnail-size\)\);[^}]*gap:\s*var\(--space-2\);/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__main\s*\{[^}]*aspect-ratio:\s*1;[^}]*overflow:\s*hidden;/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__main \.ant-image-img\s*\{[^}]*object-fit:\s*cover;[^}]*object-position:\s*center;/s,
    );
  });

  it("让预览切换按钮跟随图片左右边缘并保持 30px 间距", () => {
    expect(gallerySource).toContain(
      'root.style.setProperty("--ai-chat-image-preview-image-left", `${imageLeft}px`);',
    );
    expect(gallerySource).toContain(
      'root.style.setProperty("--ai-chat-image-preview-image-right", `${imageRight}px`);',
    );
    expect(gallerySource).toContain("onTransform: schedulePreviewSwitchPosition");
    expect(appCss).toContain("--ai-chat-image-preview-switch-gap:30px;");
    expect(appCss).toMatch(
      /\.ai-chat-image-preview \.ant-image-preview-switch-prev\s*\{[^}]*calc\(100% - var\(--ai-chat-image-preview-image-left\) \+ var\(--ai-chat-image-preview-switch-gap\)\)/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-image-preview \.ant-image-preview-switch-next\s*\{[^}]*calc\(var\(--ai-chat-image-preview-image-right\) \+ var\(--ai-chat-image-preview-switch-gap\)\)/s,
    );
  });

  it("让会话图片预览沿用我的创作的默认工具栏样式", () => {
    expect(gallerySource).toContain('root: "ai-chat-image-preview"');
    expect(gallerySource).not.toContain('actions: "ai-chat-image-preview__actions"');
    expect(attachmentsSource).not.toContain("imagePreviewClassNames");
    expect(appCss).not.toContain(".ai-chat-image-preview__actions");
  });
});
