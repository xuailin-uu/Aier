import { lazy, Suspense, useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useLocation } from "react-router-dom";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../components/ui";
import { RoutePerformance } from "../components/shell/RoutePerformance";
import { systemSections, systemWorkspacePath } from "../lib/workspace-navigation";
import { preloadWorkspaceRoute, workspaceFeatureLoaders } from "../lib/workspace-preload";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";
import "./system-workspace.css";

const Processes = lazy(async () => ({ default: (await workspaceFeatureLoaders["/system/ports"]()).PortProcessesPage }));
const Environment = lazy(async () => ({ default: (await workspaceFeatureLoaders["/system/environment"]()).EnvironmentVariablesPage }));
const Network = lazy(async () => ({ default: (await workspaceFeatureLoaders["/system/network"]()).NetworkPage }));

type SystemPath = typeof systemSections[number]["path"];

export function SystemWorkspace() {
  const { pathname } = useLocation();
  const primary = systemSections.find(section => section.path === pathname)?.path;
  const split = useWorkspaceTabsStore(state => state.split?.path === systemWorkspacePath);
  const [lastSection, setLastSection] = useState<SystemPath>(primary ?? systemWorkspacePath);
  const active = primary ?? lastSection;
  const [visitedProcesses, setVisitedProcesses] = useState(false);
  const [visitedEnvironment, setVisitedEnvironment] = useState(false);
  const client = useQueryClient();

  useEffect(() => {
    if (primary) setLastSection(primary);
    if (active === systemWorkspacePath) setVisitedProcesses(true);
    if (active === "/system/environment") setVisitedEnvironment(true);
  }, [active, primary]);

  const loading = <div className="route-loading">正在加载系统工具…</div>;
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
                  if (!primary && split) {
                    event.preventDefault();
                    setLastSection(path);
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
          <Suspense fallback={loading}>
            {(visitedProcesses || active === systemWorkspacePath) &&
              <div className="system-panel" hidden={active !== systemWorkspacePath}>
                <RoutePerformance path={systemWorkspacePath}><Processes selectedSection={active === systemWorkspacePath} /></RoutePerformance>
              </div>}
            {(visitedEnvironment || active === "/system/environment") &&
              <div className="system-panel" hidden={active !== "/system/environment"}>
                <RoutePerformance path="/system/environment"><Environment /></RoutePerformance>
              </div>}
            {active === "/system/network" && <RoutePerformance path={active}><Network /></RoutePerformance>}
          </Suspense>
        </div>
      </ResizablePanel>
    </ResizablePanelGroup>
  </div>;
}
