import { isTauri } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { commands, type SideBrowserAction } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";

type Update = { action: SideBrowserAction; failed?: (error: unknown) => void };
// At most one native call and one latest layout per tab, including across React remounts.
const pending = new Map<string, Update | null>();

function update(tabId: string, next: Update) {
  const busy = pending.has(tabId);
  pending.set(tabId, next);
  if (busy) return;
  void (async () => {
    let job = pending.get(tabId);
    while (job) {
      pending.set(tabId, null);
      try {
        await commandData(commands.updateAiSideBrowser(tabId, job.action));
      } catch (error) {
        job.failed?.(error);
      }
      job = pending.get(tabId);
    }
    pending.delete(tabId);
  })();
}

function visibleBounds(host: HTMLElement) {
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
  const scale = window.devicePixelRatio;
  const x = Math.ceil(left * scale), y = Math.ceil(top * scale);
  const width = Math.floor(right * scale) - x, height = Math.floor(bottom * scale) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : null;
}

export function useSideBrowser(tabId: string, active: boolean, url: string, revision: number) {
  const host = useRef<HTMLDivElement>(null);
  const [error, setError] = useState("");
  const desktop = isTauri();

  useEffect(() => () => {
    if (desktop) update(tabId, { action: { kind: "close" } });
  }, [desktop, tabId]);

  useLayoutEffect(() => {
    setError("");
    if (!desktop || !url) return;
    const element = host.current;
    if (!active || !element) {
      update(tabId, { action: { kind: "hide" } });
      return;
    }
    let disposed = false;
    let frame = 0;
    let previous = "";
    const sync = () => {
      if (disposed) return;
      cancelAnimationFrame(frame);
      frame = 0;
      // A child HWND paints above HTML portals, including modal backdrops.
      const overlay = document.querySelector('[role="dialog"][data-state="open"], [role="alertdialog"][data-state="open"], [data-radix-popper-content-wrapper]');
      const bounds = !document.hidden && !overlay && visibleBounds(element);
      const action: SideBrowserAction = bounds ? { kind: "show", url, revision, ...bounds } : { kind: "hide" };
      const key = JSON.stringify(action);
      if (previous === key) return;
      previous = key;
      update(tabId, { action, failed: (reason) => {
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
  }, [desktop, tabId, active, url, revision]);
  return { host, desktop, error };
}
