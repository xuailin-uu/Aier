import { isTauri } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef, useState } from "react";
import type { SideBrowserAction } from "../../lib/ipc/bindings";
import { errorMessage } from "../local-terminal/ipc";
import { registerSideBrowserTab, updateSideBrowser } from "./side-browser-updates";

type ClientBounds = Pick<DOMRectReadOnly, "left" | "top" | "right" | "bottom">;

export function sideBrowserRectsOverlap(browser: ClientBounds, menu: ClientBounds) {
  return Math.max(browser.left, menu.left) < Math.min(browser.right, menu.right)
    && Math.max(browser.top, menu.top) < Math.min(browser.bottom, menu.bottom);
}

function blockedByOverlay(bounds: ClientBounds) {
  if (document.querySelector('[role="dialog"][data-state="open"], [role="alertdialog"][data-state="open"]')) {
    return true;
  }
  return Array.from(document.querySelectorAll("[data-radix-popper-content-wrapper]")).some((wrapper) => {
    const replyOverlay = wrapper.querySelector("[data-ai-reply-context-menu], [data-ai-reply-link-preview]");
    return !replyOverlay || sideBrowserRectsOverlap(bounds, replyOverlay.getBoundingClientRect());
  });
}

function visibleBounds(host: HTMLElement): ClientBounds {
  const rect = host.getBoundingClientRect();
  let left = Math.max(0, rect.left), top = Math.max(0, rect.top);
  let right = Math.min(window.innerWidth, rect.right), bottom = Math.min(window.innerHeight, rect.bottom);
  for (let node = host.parentElement; node; node = node.parentElement) {
    const style = getComputedStyle(node);
    const boundary = node.getBoundingClientRect();
    if (style.overflowX !== "visible") {
      left = Math.max(left, boundary.left + node.clientLeft);
      right = Math.min(right, boundary.left + node.clientLeft + node.clientWidth);
    }
    if (style.overflowY !== "visible") {
      top = Math.max(top, boundary.top + node.clientTop);
      bottom = Math.min(bottom, boundary.top + node.clientTop + node.clientHeight);
    }
  }
  return { left, top, right, bottom };
}

function nativeBounds({ left, top, right, bottom }: ClientBounds) {
  const scale = window.devicePixelRatio;
  const x = Math.ceil(left * scale), y = Math.ceil(top * scale);
  const width = Math.floor(right * scale) - x, height = Math.floor(bottom * scale) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : null;
}

export function useSideBrowser(tabId: string, active: boolean, url: string, revision: number) {
  const host = useRef<HTMLDivElement>(null);
  const [error, setError] = useState("");
  const desktop = isTauri();

  const needsView = desktop && active && Boolean(url);

  useLayoutEffect(() => {
    if (!desktop) return;
    const unregister = registerSideBrowserTab(tabId);
    return () => {
      unregister();
      updateSideBrowser({ tabId, action: { kind: "close" } });
    };
  }, [desktop, tabId]);

  // A pane change hides the controller without navigating away from a form.
  // Removing the tab above or switching to a different native browser releases it.
  useLayoutEffect(() => {
    if (!needsView) return;
    return () => { updateSideBrowser({ tabId, action: { kind: "hide" } }); };
  }, [needsView, tabId]);

  useLayoutEffect(() => {
    setError("");
    const element = host.current;
    if (!needsView || !element) return;
    let disposed = false;
    let frame = 0;
    let previous = "";
    const sync = () => {
      if (disposed) return;
      cancelAnimationFrame(frame);
      frame = 0;
      // A child HWND paints above HTML portals. Reply menus and link previews normally stay in the other pane.
      const rect = visibleBounds(element);
      const bounds = !document.hidden && !blockedByOverlay(rect) && nativeBounds(rect);
      const action: SideBrowserAction = bounds
        ? { kind: "show", url, resumeUrl: null, revision, ...bounds }
        : { kind: "hide" };
      const key = JSON.stringify(action);
      if (previous === key) return;
      previous = key;
      updateSideBrowser({ tabId, action, failed: (reason) => {
        if (!disposed && previous === key) setError(errorMessage(reason));
      } });
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(sync); };
    const resize = new ResizeObserver(schedule);
    resize.observe(element);
    const portals = new MutationObserver(schedule);
    portals.observe(document.body, { childList: true });
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    document.addEventListener("visibilitychange", sync);
    sync();
    return () => {
      disposed = true;
      resize.disconnect();
      portals.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      document.removeEventListener("visibilitychange", sync);
      cancelAnimationFrame(frame);
    };
  }, [needsView, tabId, url, revision]);
  return { host, desktop, error };
}
