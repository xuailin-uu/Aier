/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./PromptLibraryPage.tsx", import.meta.url), "utf8");
const preloadSource = readFileSync(new URL("./prompt-preload.ts", import.meta.url), "utf8");
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("prompt card interactions and preloading", () => {
  it("moves card actions into the shared context menu", () => {
    expect(pageSource).toContain("<ContextMenu onOpenChange=");
    expect(pageSource).toContain('<ContextMenuItem variant="destructive"');
    expect(pageSource).toContain("memo(forwardRef<HTMLElement, PromptCardViewProps>");
    expect(pageSource).toContain("...articleProps");
    expect(pageSource).toContain("ref={ref}");
    expect(pageSource).not.toContain('<footer className="prompt-card__actions">');
  });

  it("keeps an icon-only copy action in the card header", () => {
    const headerStart = pageSource.indexOf('<header className="prompt-card__header">');
    const headerEnd = pageSource.indexOf("</header>", headerStart);
    const copyButton = pageSource.indexOf("<CopyButton", headerStart);

    expect(copyButton).toBeGreaterThan(headerStart);
    expect(copyButton).toBeLessThan(headerEnd);
    expect(appCss).toMatch(/\.prompt-card__copy \{[\s\S]*?width: 1\.75rem;[\s\S]*?background: transparent;/);
    expect(appCss).toContain(".prompt-card__copy .copy-button__label");
  });

  it("uses a faded preview edge and preloads content plus the editor asynchronously", () => {
    expect(appCss).toMatch(/\.prompt-card__preview \{[\s\S]*?mask-image: linear-gradient/);
    expect(pageSource).toContain("new IntersectionObserver(");
    expect(pageSource).toContain('rootMargin: "280px 0px"');
    expect(preloadSource).toContain("queryClient.prefetchQuery");
    expect(preloadSource).toContain("preloadPromptMarkdownEditor");
    expect(preloadSource).toContain("requestIdleCallback");
  });
});
