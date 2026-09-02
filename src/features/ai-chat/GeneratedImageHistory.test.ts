/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  generatedImageHistoryQueryKey,
  generatedImagePageSize,
} from "./GeneratedImageHistory";

const historySource = readFileSync(new URL("./GeneratedImageHistory.tsx", import.meta.url), "utf8");
const sidebarSource = readFileSync(new URL("./AiChatSidebar.tsx", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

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
      /\.ai-chat-sidebar__creation-grid\s*\{[^}]*grid-template-columns:repeat\(3,minmax\(0,1fr\)\);/s,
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

  it("使用真实分页查询并支持日期、格式和质量筛选", () => {
    expect(generatedImageHistoryQueryKey).toEqual(["ai", "chat", "generated-images"]);
    expect(generatedImagePageSize).toBe(12);
    expect(historySource).toContain("commands.listAiGeneratedImages");
    expect(historySource).toContain('type="date"');
    expect(historySource).toContain('aria-label="图片格式"');
    expect(historySource).toContain('aria-label="生成质量"');
    expect(historySource).toContain("<ElementPagination");
    expect(historySource).toContain('layout="prev, pager, next, total"');
  });

  it("用响应式网格替换对话正文并保留查看原对话入口", () => {
    expect(historySource).toContain('className="ai-chat-creations__grid"');
    expect(historySource).toContain("onOpenConversation(image.conversation)");
    expect(appCss).toMatch(
      /\.ai-chat-creations__grid\s*\{[^}]*grid-template-columns:repeat\(auto-fill,minmax\(13rem,1fr\)\);/s,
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
