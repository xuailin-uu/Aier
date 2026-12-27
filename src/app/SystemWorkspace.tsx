import { useWorkspaceLeases, WorkspacePaneContext } from "../lib/workspace-resources";
import { lazy, Suspense, useContext } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useLocation } from "react-router-dom";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../components/ui";
import { RoutePerformance } from "../components/shell/RoutePerformance";
import { isSystemPath, systemSections, systemWorkspacePath } from "../lib/workspace-navigation";
import { preloadWorkspaceRoute, workspaceFeatureLoaders } from "../lib/workspace-preload";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";
import "./system-workspace.css";

const Processes = lazy(async () => ({ default: (await workspaceFeatureLoaders["/system/ports"]()).PortProcessesPage }));
const Environment = lazy(async () => ({ default: (await workspaceFeatureLoaders["/system/environment"]()).EnvironmentVariablesPage }));
const Network = lazy(async () => ({ default: (await workspaceFeatureLoaders["/system/network"]()).NetworkPage }));

export function SystemWorkspace() {
  const { pathname } = useLocation();
  const pane = useContext(WorkspacePaneContext)?.pane ?? "primary";
  const systemPath = useWorkspaceTabsStore(state => state.systemPath);
  const selectSystemSection = useWorkspaceTabsStore(state => state.selectSystemSection);
  const active = pane === "primary" && isSystemPath(pathname) ? pathname : systemPath;
  const leases = useWorkspaceLeases();
  const client = useQueryClient();

  const loading = <div className="route-loading loading-state loading-state--fill" role="status">正在加载系统工具…</div>;
  return <div className="system-workspace split-pane-page">
    <ResizablePanelGroup orientation="horizontal">
      <ResizablePanel defaultSize="18rem" minSize="14rem" maxSize="45%" groupResizeBehavior="preserve-pixel-size">
        <aside className="system-sidebar">
          <header>系统</header>
          <nav aria-label="系统功能">
            {systemSections.map(({ path, label, icon: Icon }) => (
              <Link key={path} to={path} className="feature-sidebar-menu split-pane-list-item"
                aria-current={active === path ? "page" : undefined}
                onFocus={() => void preloadWorkspaceRoute(path, client)}
                onPointerEnter={() => void preloadWorkspaceRoute(path, client)}
                onClick={event => {
                  if (pane === "split") {
                    event.preventDefault();
                    selectSystemSection(path);
                  }
                }}>
                <Icon size={19} aria-hidden="true" />{label}
              </Link>
            ))}
          </nav>
        </aside>
      </ResizablePanel>
      <ResizableHandle aria-label="调整系统侧栏宽度" />
      <ResizablePanel minSize="320px">
        <div className="system-content">
          {systemSections.map(({ path }) => {
            const live = pane !== "retained" && path === active;
            if (!live && !leases.includes(path)) return null;
            return <div className="system-panel" hidden={!live} key={path}>
              <WorkspacePaneContext.Provider value={{ path, pane: live ? pane : "retained" }}>
                <Suspense fallback={loading}>
                  <RoutePerformance path={path}>
                    {path === systemWorkspacePath ? <Processes selectedSection={live} />
                      : path === "/system/environment" ? <Environment /> : <Network />}
                  </RoutePerformance>
                </Suspense>
              </WorkspacePaneContext.Provider>
            </div>;
          })}
        </div>
      </ResizablePanel>
    </ResizablePanelGroup>
  </div>;
}
