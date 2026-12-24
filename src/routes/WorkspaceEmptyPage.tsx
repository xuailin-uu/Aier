import { PanelsTopLeft } from "lucide-react";

import { useUiStore } from "../stores/ui-store";

export function WorkspaceEmptyPage() {
  const tabsEnabled = useUiStore((state) => state.workspaceTabsEnabled);
  return (
    <div className="page">
      <section className="empty-panel empty-panel--card" aria-labelledby="workspace-empty-title">
        <span className="empty-panel__icon" aria-hidden="true">
          <PanelsTopLeft size={22} />
        </span>
        <h2 id="workspace-empty-title">{tabsEnabled ? "全部标签页已关闭" : "选择一个工具"}</h2>
        <p>从功能区打开任意工具，开始新的操作。</p>
      </section>
    </div>
  );
}
