import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "sonner";

import { createWindowTitlebarController } from "../../lib/window-titlebar";

const updateFrame = createWindowTitlebarController((decorated) => getCurrentWindow().setDecorations(decorated));
const reportFrameError = () => { toast.error("无法切换窗口标题栏，请重新切换导航布局。"); };
type WindowAction = "minimize" | "maximize" | "close";

export function useWindowTitlebar(enabled: boolean) {
  const [integrated, setIntegrated] = useState(false);
  const [maximized, setMaximized] = useState(false);
  const [pending, setPending] = useState<WindowAction | null>(null);
  const busy = useRef(false);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (isTauri()) updateFrame(false, { changed: () => {}, failed: reportFrameError });
    };
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    updateFrame(enabled, { changed: setIntegrated, failed: reportFrameError });
  }, [enabled]);

  useEffect(() => {
    if (!integrated || !isTauri()) return;
    let disposed = false;
    let refreshing = false;
    let refreshAgain = false;
    let unlisten: (() => void) | undefined;
    const window = getCurrentWindow();
    const refreshMaximized = async () => {
      refreshAgain = true;
      if (refreshing || disposed) return;
      refreshing = true;
      try {
        do {
          refreshAgain = false;
          const value = await window.isMaximized();
          if (!disposed) setMaximized(value);
        } while (!disposed && refreshAgain);
      } catch {
        if (!disposed) toast.error("无法读取窗口状态。");
      } finally {
        refreshing = false;
      }
    };
    void window.onResized(() => { void refreshMaximized(); }).then((release) => {
      if (disposed) release();
      else { unlisten = release; void refreshMaximized(); }
    }).catch(() => { if (!disposed) toast.error("无法监听窗口状态。"); });
    return () => { disposed = true; unlisten?.(); };
  }, [integrated]);

  async function act(action: WindowAction) {
    if (!isTauri() || busy.current) return;
    busy.current = true;
    setPending(action);
    try {
      const window = getCurrentWindow();
      if (action === "minimize") await window.minimize();
      else if (action === "maximize") await window.toggleMaximize();
      // close() emits CloseRequested, preserving WorkspaceProtection and the
      // backend shutdown path. destroy() would bypass both.
      else await window.close();
    } catch {
      toast.error(action === "close" ? "无法关闭窗口，请重试。" : "无法调整窗口，请重试。");
    } finally {
      busy.current = false;
      if (mounted.current) setPending(null);
    }
  }

  return { integrated, maximized, pending, act };
}
