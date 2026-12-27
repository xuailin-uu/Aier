import { useEffect } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { useProtectWorkspace } from "../../components/shell/WorkspaceProtection";
import type { CaptureViewHandoff } from "../../lib/ipc/bindings";
import { readPageMetadata, runWorkspaceOperation } from "../../lib/workspace-resources";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { closeCollectionObserver } from "./observer";

function position() {
  return readPageMetadata<CaptureViewHandoff | null>("/api", "position", null)?.collections;
}

// A closed tab can be absent from the React tree. Keep its confirmation and
// explicit release available without importing the editor or response viewers.
export function useCollectionLifetime() {
  useProtectWorkspace("/api", () => {
    const view = position();
    if (!view?.active) return null;
    return {
      description: "接口集合有正在执行的请求或连接，关闭将中断这些任务。",
      preserveOnNavigate: true,
      collectionObserver: view.observerId,
      discard: () => closeCollectionObserver(view.observerId),
    };
  });
  useEffect(() => useWorkspaceTabsStore.subscribe(({tabPaths}, previous) => {
    if (!isTauri() || !previous.tabPaths.includes("/api") || tabPaths.includes("/api")) return;
    const view = position();
    if (!view) return;
    void runWorkspaceOperation("", () => closeCollectionObserver(view.observerId)).catch(error =>
      toast.error(error?.message ?? "接口集合仍在释放，请稍后重试"));
  }), []);
}
