/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  creationDateLabel,
  generatedImageHistoryQueryKey,
  generatedImagePageSize,
} from "./GeneratedImageHistory";

const historySource = readFileSync(new URL("./GeneratedImageHistory.tsx", import.meta.url), "utf8");
const sidebarSource = readFileSync(new URL("./AiChatSidebar.tsx", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

function localIso(year: number, month: number, day: number, hour: number, minute: number): string {
  return new Date(year, month - 1, day, hour, minute).toISOString();
}

describe("我的创作", () => {
  it("在侧栏提供左对齐入口、右箭头和三张最新作品预览", () => {
    expect(sidebarSource).toContain("<GeneratedImageSidebarSection");
    expect(sidebarSource).toContain("<MessageSquarePlus");
    expect(sidebarSource).toContain("搜索会话");
    expect(historySource).toContain("<ChevronRight");
    expect(historySource).toContain("pageSize: 3");
    expect(appCss).toMatch(
      /\.ai-chat-sidebar-action\s*\{[^}]*justify-content:flex-start;[^}]*text-align:left;/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-sidebar__creation-grid\s*\{[^}]*grid-template-columns:repeat\(3,var\(--ai-chat-creation-thumbnail-size\)\);[^}]*overflow:clip;/s,
    );
  });

  it("从侧栏创作缩略图打开作品所属会话", () => {
    const sectionStart = historySource.indexOf("export function GeneratedImageSidebarSection");
    const sectionEnd = historySource.indexOf("type FormatFilter", sectionStart);
    const sectionSource = historySource.slice(sectionStart, sectionEnd);

    expect(sectionSource).toContain("onOpenConversation: (conversation: AiChatConversation) => void;");
    expect(sectionSource).toContain("onClick={() => onOpenConversation(image.conversation)}");
    expect(sidebarSource).toContain("onOpenConversation={onSelect}");
  });

  it("按滚动位置加载作品并支持关键词、日期、格式和质量组合筛选", () => {
    expect(generatedImageHistoryQueryKey).toEqual(["ai", "chat", "generated-images"]);
    expect(generatedImagePageSize).toBe(15);
    expect(historySource).toContain("commands.listAiGeneratedImages");
    expect(historySource).toContain("<DatePicker.RangePicker");
    expect(historySource).toContain("search: search || null");
    expect(historySource).toContain('aria-label="图片格式"');
    expect(historySource).toContain('aria-label="生成质量"');
    expect(historySource).toContain("useInfiniteQuery");
    expect(historySource).toContain("fetchNextPage({ cancelRefetch: false })");
    expect(historySource).not.toContain("<ElementPagination");
    expect(appCss).not.toContain(".ai-chat-creations__pagination");
  });

  it("卡片和筛选器只使用生图质量选择器中的质量", () => {
    expect(historySource).toContain("imageGenerationQualityOptions.map");
    expect(historySource).toContain(
      "image.quality ?? defaultImageGenerationOptions.quality",
    );
    expect(historySource).not.toContain("未知质量");
    expect(historySource).not.toContain('<SelectItem value="unknown">');
  });

  it("仅显示图片，并通过右键菜单提供下载和查看会话操作", () => {
    expect(historySource).toContain('className="ai-chat-creations__grid"');
    expect(historySource).toContain("<ContextMenu");
    expect(historySource).toContain("<ContextMenuTrigger asChild>");
    expect(historySource).toContain("onSelect={() => saveImage.mutate(image.attachment.id)}");
    expect(historySource).toContain("下载");
    expect(historySource).toContain(
      "<ContextMenuItem onSelect={() => onOpenConversation(image.conversation)}>",
    );
    expect(historySource).not.toContain('className="ai-chat-creation-card__content"');
    expect(appCss).toMatch(
      /\.ai-chat-creations__grid\s*\{[^}]*grid-template-columns:repeat\(auto-fill,minmax\(13rem,1fr\)\);/s,
    );
  });

  it("按今天、最近七天和更早日期精简悬停时间", () => {
    const now = new Date(2024, 11, 13, 12, 0);
    expect(creationDateLabel(localIso(2024, 12, 13, 9, 5), now)).toBe("09:05");
    expect(creationDateLabel(localIso(2024, 12, 12, 23, 43), now)).toBe("星期四");
    expect(creationDateLabel(localIso(2024, 12, 6, 23, 43), now)).toBe("星期五");
    expect(creationDateLabel(localIso(2024, 12, 5, 23, 43), now)).toBe("12月5日");
  });

  it("在图片悬停层两端使用毛玻璃信息背景", () => {
    expect(historySource).toContain('className="ai-chat-creation-card__overlay"');
    expect(historySource).toContain('className="ai-chat-creation-card__details"');
    expect(appCss).toMatch(
      /\.ai-chat-creation-card__overlay\s*\{[^}]*opacity:0;[^}]*transition:/s,
    );
    expect(appCss).toMatch(
      /\.ai-chat-creation-card__overlay > time,.ai-chat-creation-card__details\s*\{[^}]*background:var\(--overlay\);[^}]*backdrop-filter:blur\(8px\) saturate\(135%\);/s,
    );
  });

  it("限制缩略图读取并发和队列，卸载时取消未开始任务", () => {
    expect(historySource).toContain("const maxConcurrentThumbnailLoads = 3;");
    expect(historySource).toContain(
      "const maxQueuedThumbnailLoads = generatedImagePageSize + 3;",
    );
    expect(historySource).toContain("return () => controller.abort();");
    expect(historySource).toContain('setOriginalUrl("")');
  });
});
