import { LayoutDashboard, PanelsTopLeft } from "lucide-react";
import { Link } from "react-router-dom";

export function WorkspaceEmptyPage() {
  return (
    <div className="page">
      <section className="empty-panel" aria-labelledby="workspace-empty-title">
        <span className="empty-panel__icon" aria-hidden="true">
          <PanelsTopLeft size={22} />
        </span>
        <h2 id="workspace-empty-title">全部标签页已关闭</h2>
        <p>从功能区打开任意工具，或返回工作台开始新的操作。</p>
        <Link
          className="button button--secondary workspace-empty__action"
          to="/workbench"
          viewTransition
        >
          <LayoutDashboard size={15} aria-hidden="true" />
          打开工作台
        </Link>
      </section>
    </div>
  );
}
