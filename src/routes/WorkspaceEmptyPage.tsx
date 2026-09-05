import { PanelsTopLeft } from "lucide-react";

export function WorkspaceEmptyPage() {
  return (
    <div className="page">
      <section className="empty-panel" aria-labelledby="workspace-empty-title">
        <span className="empty-panel__icon" aria-hidden="true">
          <PanelsTopLeft size={22} />
        </span>
        <h2 id="workspace-empty-title">全部标签页已关闭</h2>
        <p>从功能区打开任意工具，开始新的操作。</p>
      </section>
    </div>
  );
}
