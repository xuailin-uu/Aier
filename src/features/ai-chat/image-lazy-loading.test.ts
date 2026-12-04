/// <reference types="node" />

import { readFileSync } from "node:fs";

import { afterEach, describe, expect, it, vi } from "vitest";

import { observeElementNearViewport } from "./image-lazy-visibility";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const gallerySource = readFileSync(new URL("./GeneratedImageGallery.tsx", import.meta.url), "utf8");
const visibilitySource = readFileSync(
  new URL("./image-lazy-visibility.ts", import.meta.url),
  "utf8",
);
const sidebarSource = readFileSync(new URL("./AiChatSidebar.tsx", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

const storedCardStart = pageSource.indexOf("function StoredMessageAttachmentCard");
const storedCardEnd = pageSource.indexOf("function emptyUsage", storedCardStart);
const storedCardSource = pageSource.slice(storedCardStart, storedCardEnd);

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("AI 会话图片一次性懒加载", () => {
  it("普通消息图片首次进入预加载范围后保留资源", () => {
    expect(storedCardSource).toContain('if (attachment.kind !== "image" || isVisible) return;');
    expect(storedCardSource).toContain(
      "return observeElementNearViewport(card, () => setIsVisible(true));",
    );
    expect(storedCardSource).toContain(
      'if (attachment.kind !== "image" || !isVisible) return;',
    );
    expect(storedCardSource).not.toContain("setThumbnailUrl(\"\");");
    expect(storedCardSource).not.toContain("setOriginalUrl(\"\");");
  });

  it("普通消息图片首次读取时使用 Ant Design 图片骨架屏", () => {
    expect(pageSource).toContain('import Skeleton from "antd/es/skeleton";');
    expect(storedCardSource).toContain(
      "<Skeleton.Image active styles={historyImageSkeletonStyles} />",
    );
    expect(pageSource).toContain(
      'root: { display: "block", width: "100%", height: "100%" }',
    );
    expect(pageSource).toContain('content: { width: "100%", height: "100%" }');
    expect(storedCardSource).toContain("ai-chat-history-image-skeleton");
    expect(storedCardSource).not.toContain(
      '<LoaderCircle className="ai-element-attachment__loading"',
    );
    expect(appCss).toMatch(
      /\.ai-chat-history-image-skeleton \.ant-skeleton-image\s*\{[^}]*width:\s*100%;[^}]*height:\s*100%;/s,
    );
  });

  it("生图画廊离开视口后不重置加载状态", () => {
    expect(gallerySource).toContain(
      "return observeElementNearViewport(gallery, () => setIsVisible(true));",
    );
    expect(gallerySource).not.toContain("setIsVisible(Boolean(entry?.isIntersecting))");
  });

  it("初次自动滚动完成后无需人工滚动即可触发图片读取", () => {
    expect(visibilitySource).toContain(
      'scrollTarget.addEventListener("scroll", revealIfWithinPreloadRange, {',
    );
    expect(visibilitySource).toContain("once: true");
    expect(visibilitySource.match(/window\.requestAnimationFrame/g)).toHaveLength(2);
    expect(visibilitySource).toContain("revealIfWithinPreloadRange();");
    expect(visibilitySource).toContain("observer?.disconnect();");
    expect(visibilitySource).toContain(
      'scrollTarget.removeEventListener("scroll", revealIfWithinPreloadRange);',
    );
  });

  it("初次布局稳定后的下一帧主动揭示已进入窗口的图片", () => {
    const frames: FrameRequestCallback[] = [];
    const disconnectObserver = vi.fn();
    let elementTop = 900;
    const viewport = {
      addEventListener: vi.fn(),
      getBoundingClientRect: () => ({ bottom: 600, left: 0, right: 800, top: 0 }),
      removeEventListener: vi.fn(),
    } as unknown as HTMLElement;
    const element = {
      closest: () => viewport,
      getBoundingClientRect: () => ({
        bottom: elementTop + 100,
        left: 0,
        right: 100,
        top: elementTop,
      }),
    } as unknown as HTMLElement;
    const onVisible = vi.fn();

    vi.stubGlobal("window", {
      cancelAnimationFrame: vi.fn(),
      innerHeight: 600,
      innerWidth: 800,
      requestAnimationFrame: vi.fn((callback: FrameRequestCallback) => {
        frames.push(callback);
        return frames.length;
      }),
    });
    vi.stubGlobal(
      "IntersectionObserver",
      class MockIntersectionObserver {
        disconnect = disconnectObserver;
        observe = vi.fn();
      },
    );

    const stop = observeElementNearViewport(element, onVisible);
    expect(onVisible).not.toHaveBeenCalled();

    elementTop = 100;
    frames.shift()?.(0);
    frames.shift()?.(16);

    expect(onVisible).toHaveBeenCalledOnce();
    expect(disconnectObserver).toHaveBeenCalledOnce();
    expect(viewport.removeEventListener).toHaveBeenCalledWith(
      "scroll",
      expect.any(Function),
    );
    stop();
  });

  it("历史生图结果读取时使用骨架屏，生成中继续使用生图动画", () => {
    expect(gallerySource).toContain('import Skeleton from "antd/es/skeleton";');
    expect(gallerySource).toContain("{generating ? (");
    expect(gallerySource).toContain('<AgentActivityIcon name="image-generation" playing />');
    expect(gallerySource).toContain(
      "<Skeleton.Image active styles={generatedImageSkeletonStyles} />",
    );
    expect(gallerySource).not.toContain("<Skeleton.Image active={isVisible}");
    expect(gallerySource).toContain("ai-chat-generated-gallery__skeleton");
    expect(appCss).toMatch(
      /\.ai-chat-generated-gallery__skeleton \.ant-skeleton-image\s*\{[^}]*width:\s*100%;[^}]*height:\s*100%;/s,
    );
  });

  it("渐进生成更新附件对象时不重复读取已加载图片", () => {
    expect(gallerySource).toContain("void generatedAttachmentUrl(attachment.id)");
    expect(gallerySource).toContain(
      "[attachment.id, attachment.kind, isVisible, onResourceChange, retryVersion]",
    );
    expect(gallerySource).not.toContain(
      "[attachment, isVisible, onResourceChange, retryVersion]",
    );
  });

  it("会话列表首次和增量加载均使用条状骨架屏", () => {
    expect(sidebarSource).toContain('import Skeleton from "antd/es/skeleton";');
    expect(sidebarSource).toContain(
      '<Skeleton.Input active block size="small" style={{ width }} />',
    );
    expect(sidebarSource).toContain("loadingConversations ? (");
    expect(sidebarSource).toContain("<ConversationListSkeleton compact />");
    expect(pageSource).toContain(
      "const [loadingConversations, setLoadingConversations] = useState(true);",
    );
    expect(pageSource).toContain("loadingConversations={loadingConversations}");
    expect(appCss).toMatch(
      /\.ai-chat-sidebar__skeleton-row \.ant-skeleton-input\s*\{[^}]*height:\s*\.75rem;/s,
    );
  });
});
