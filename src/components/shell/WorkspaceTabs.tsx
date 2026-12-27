import {
  memo,
  useEffect,
  useLayoutEffect,
  useRef,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import {
  useCompositionLease, useReleaseClosedPositions, useWindowVisibility, useWorkspaceLeases, WorkspacePaneContext,
} from "../../lib/workspace-resources";
import type { DragEndEvent } from "@dnd-kit/core";
import { MoreTabs, useTabOverflow } from "../ui/TabOverflow";
import { DragDropContext, useSortableDrag } from "../ui/DragDrop";
import {
  horizontalListSortingStrategy,
  SortableContext,
} from "@dnd-kit/sortable";
import {
  CopyX,
  ListX,
  PanelBottom,
  PanelRight,
  PanelTopClose,
  X,
} from "lucide-react";
import * as Tabs from "radix-ui/tabs";
import { useLocation, useNavigate } from "react-router-dom";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../ui/ContextMenu";
import { useUiStore } from "../../stores/ui-store";
import { trackLayoutDrag } from "../../lib/layout-drag";
import { useWorkspaceProtection } from "./WorkspaceProtection";
import {
  workspaceEmptyPath,
  workspaceTabPath,
  workspaceNavigationItem,
  type NavigationItem,
} from "../../lib/workspace-navigation";
import {
  normalizeWorkspaceSplitRatio,
  useWorkspaceTabsStore,
  workspacePathAfterClose,
  workspaceTabRoute,
  type WorkspaceSplit,
  type WorkspaceSplitDirection,
} from "../../stores/workspace-tabs-store";

type WorkspaceTabsProps = {
  hidden?: boolean;
  renderWorkspaceRoute: (path: string) => ReactNode;
};

export function WorkspaceTabs({ hidden = false, renderWorkspaceRoute }: WorkspaceTabsProps) {
  const tabsEnabled = useUiStore((state) => state.workspaceTabsEnabled);
  const { pathname } = useLocation();
  const workspacePath = workspaceTabPath(pathname);
  const navigate = useNavigate();
  const split = useWorkspaceTabsStore((state) => state.split);
  const tabPaths = useWorkspaceTabsStore((state) => state.tabPaths);
  const closeSplit = useWorkspaceTabsStore((state) => state.closeSplit);
  const openTab = useWorkspaceTabsStore((state) => state.openTab);
  const setSplitRatio = useWorkspaceTabsStore((state) => state.setSplitRatio);
  const showEmptyWorkspace = useWorkspaceTabsStore((state) => state.showEmptyWorkspace);
  const activeItem = workspaceNavigationItem(workspacePath);
  const effectiveSplit = split?.path === workspacePath ? null : split;
  const visibleTabPaths = activeItem && !tabPaths.includes(workspacePath)
    ? [...tabPaths, workspacePath]
    : tabPaths;

  useLayoutEffect(() => {
    if (pathname === workspaceEmptyPath) {
      showEmptyWorkspace();
      return;
    }
    openTab(pathname);
  }, [pathname, openTab, showEmptyWorkspace]);

  const protection = useWorkspaceProtection();
  const visible = useWindowVisibility() && !hidden;
  const pinned = useWorkspaceLeases();
  const leases = [...new Set(pinned.map(workspaceTabPath))];
  const retained = leases.filter(path => !visibleTabPaths.includes(path));
  const mountedPaths = retained.length ? [...visibleTabPaths, ...retained] : visibleTabPaths;
  useReleaseClosedPositions(mountedPaths);
  const handleTabChange = (path: string) => {
    const hidden = protection.paths().filter((guarded) => guarded !== path && effectiveSplit?.path !== guarded);
    void protection.request(hidden, () => { if (effectiveSplit?.path === path) closeSplit(); navigate(workspaceTabRoute(path), { viewTransition: true }); }, "navigate");
  };

  return (
    <Tabs.Root
      className={tabsEnabled ? "workspace-shell" : "workspace-shell workspace-shell--without-tabs"}
      hidden={hidden}
      value={activeItem ? workspacePath : ""}
      activationMode="manual"
      onValueChange={handleTabChange}
    >
      {tabsEnabled && (
        <WorkspaceTabBar
          activePath={workspacePath}
          split={effectiveSplit}
          tabPaths={visibleTabPaths}
        />
      )}
      <WorkspaceView
        tabsEnabled={tabsEnabled}
        activePath={workspacePath}
        hasActiveItem={Boolean(activeItem)}
        split={effectiveSplit}
        tabPaths={mountedPaths}
        foreground={visible}
        leases={leases}
        renderWorkspaceRoute={renderWorkspaceRoute}
        onCloseSplit={() => { void protection.request(effectiveSplit ? [effectiveSplit.path] : [], closeSplit, "navigate"); }}
        onSplitRatioChange={setSplitRatio}
      />
    </Tabs.Root>
  );
}

type WorkspaceTabBarProps = {
  activePath: string;
  split: WorkspaceSplit | null;
  tabPaths: string[];
};

function WorkspaceTabBar({ activePath, split, tabPaths }: WorkspaceTabBarProps) {
  const navigate = useNavigate();
  const protection = useWorkspaceProtection();
  const request = (paths: string[], action: () => void, reason?: "navigate" | "close") => { void protection.request(paths, action, reason); };
  const suppressActivationRef = useRef(false);
  const closeTab = useWorkspaceTabsStore((state) => state.closeTab);
  const closeOtherTabs = useWorkspaceTabsStore((state) => state.closeOtherTabs);
  const closeAllTabs = useWorkspaceTabsStore((state) => state.closeAllTabs);
  const closeSplit = useWorkspaceTabsStore((state) => state.closeSplit);
  const reorderTab = useWorkspaceTabsStore((state) => state.reorderTab);
  const splitTab = useWorkspaceTabsStore((state) => state.splitTab);
  const { strip, visible, hidden } = useTabOverflow(tabPaths, activePath, path => path);

  const releaseActivation = () => {
    window.setTimeout(() => {
      suppressActivationRef.current = false;
    }, 0);
  };

  const handleActivate = (path: string) => {
    if (suppressActivationRef.current) return;
    request(protection.paths().filter((guarded) => guarded !== path && split?.path !== guarded), () => { if (split?.path === path) closeSplit(); navigate(workspaceTabRoute(path), { viewTransition: true }); }, "navigate");
  };

  const handleClose = (path: string) => {
    request([path], () => closeConfirmed(path));
  };
  const closeConfirmed = (path: string) => {
    const primaryPaths = tabPaths.filter((candidate) => candidate !== split?.path);
    const fallbackPath = workspacePathAfterClose(primaryPaths, path);
    const isActive = activePath === path;
    closeTab(path);
    if (isActive) {
      navigate(workspaceTabRoute(fallbackPath), { viewTransition: true });
      return;
    }
    window.requestAnimationFrame(() => {
      document
        .querySelector<HTMLElement>(".workspace-tab__select[data-state='active']")
        ?.focus();
    });
  };

  const handleCloseOthers = (path: string) => {
    request(tabPaths.filter((candidate) => candidate !== path), () => { closeOtherTabs(path); navigate(workspaceTabRoute(path), { viewTransition: true }); });
  };

  const handleCloseAll = () => {
    request(tabPaths, () => { closeAllTabs(); navigate(workspaceEmptyPath, { viewTransition: true }); });
    window.requestAnimationFrame(() => document.getElementById("workspace-content")?.focus());
  };

  const handleSplit = (path: string, direction: WorkspaceSplitDirection) => {
    const primaryPath = activePath === path ? split?.path ?? workspacePathAfterClose(tabPaths, path) : activePath;
    request(protection.paths().filter((guarded) => guarded !== path && guarded !== primaryPath), () => {
      splitTab(path, direction);
      if (activePath === path) navigate(workspaceTabRoute(primaryPath), { viewTransition: true });
    }, "navigate");
  };

  const handleDragEnd = (event: DragEndEvent) => {
    if (event.over) {
      reorderTab(String(event.active.id), String(event.over.id));
    }
    releaseActivation();
  };

  return (
    <div className="workspace-tabs">
      <div ref={strip} className="tab-strip"><DragDropContext keyboard={false}
        onDragStart={() => {
          suppressActivationRef.current = true;
        }}
        onDragCancel={releaseActivation}
        onDragEnd={handleDragEnd}
      >
        <Tabs.List className="workspace-tabs__list" aria-label="已打开页面">
          <SortableContext items={visible} strategy={horizontalListSortingStrategy}>
            {visible.map((path) => {
              const item = workspaceNavigationItem(path);
              if (!item) return null;

              return (
                <SortableWorkspaceTab
                  item={item}
                  path={path}
                  splitDirection={split?.path === path ? split.direction : null}
                  tabCount={tabPaths.length}
                  key={path}
                  onActivate={() => handleActivate(path)}
                  onClose={() => handleClose(path)}
                  onCloseOthers={() => handleCloseOthers(path)}
                  onCloseSplit={() => request(split ? [split.path] : [], closeSplit, "navigate")}
                  onSplit={(direction) => handleSplit(path, direction)}
                />
              );
            })}
          </SortableContext>
        </Tabs.List>
      </DragDropContext>
        <MoreTabs tabs={hidden} getKey={path => path} label="更多工作标签页"
          render={path => <span>{workspaceNavigationItem(path)?.label ?? path}</span>} onSelect={handleActivate} />
      </div>

      <button
        className="workspace-tabs__close-all"
        type="button"
        disabled={tabPaths.length === 0}
        aria-label="关闭全部标签页"
        title="关闭全部标签页"
        onClick={handleCloseAll}
      >
        <ListX size={16} strokeWidth={1.75} aria-hidden="true" />
      </button>
    </div>
  );
}

type WorkspaceViewProps = {
  foreground: boolean;
  leases: readonly string[];
  tabsEnabled: boolean;
  activePath: string;
  hasActiveItem: boolean;
  onCloseSplit: () => void;
  onSplitRatioChange: (ratio: number) => void;
  renderWorkspaceRoute: (path: string) => ReactNode;
  split: WorkspaceSplit | null;
  tabPaths: string[];
};

type WorkspaceViewStyle = CSSProperties & {
  "--workspace-split-ratio"?: string;
};

const WorkspaceView = memo(function WorkspaceView({
  activePath,
  foreground,
  leases,
  hasActiveItem,
  onCloseSplit,
  onSplitRatioChange,
  renderWorkspaceRoute,
  tabsEnabled,
  split,
  tabPaths,
}: WorkspaceViewProps) {
  const focusPane = useWorkspaceTabsStore(state => state.focusPane);
  const composition = useCompositionLease();
  const className = split
    ? `workspace-view workspace-view--split-${split.direction}`
    : "workspace-view";
  const style: WorkspaceViewStyle | undefined = split
    ? { "--workspace-split-ratio": `${split.ratio}%` }
    : undefined;

  return (
    <div className={className} style={style}>
      {tabPaths.map((path) => {
        const isPrimary = hasActiveItem && path === activePath;
        const isSplit = split?.path === path;
        const live = foreground && (isPrimary || isSplit);
        if (!live && !leases.includes(path)) return null;
        const pane = isSplit ? "split" : "primary";
        const focus = () => { if (live) focusPane(pane); };

        return (
          <main
            className={
              isPrimary
                ? "content-area workspace-cached-page workspace-cached-page--primary workspace-page-transition"
                : isSplit
                  ? "content-area workspace-cached-page workspace-cached-page--split"
                  : "content-area workspace-cached-page"
            }
            id={live && isPrimary ? "workspace-content" : undefined}
            role={tabsEnabled ? "tabpanel" : undefined}
            aria-label={workspaceNavigationItem(path)?.label}
            data-page-state={live ? "active" : "protected"}
            aria-hidden={!live}
            hidden={!live}
            onPointerDownCapture={focus}
            onFocusCapture={focus}
            onCompositionStartCapture={() => composition.start(workspaceTabRoute(path))}
            onCompositionEndCapture={composition.end}
            tabIndex={-1}
            key={path}
          >
            <WorkspacePaneContext.Provider value={{ path, pane: live ? pane : "retained" }}>
              {renderWorkspaceRoute(path)}
            </WorkspacePaneContext.Provider>
          </main>
        );
      })}

      {foreground && !hasActiveItem && activePath === workspaceEmptyPath && (
        <main
          className="content-area workspace-cached-page workspace-cached-page--primary workspace-page-transition"
          id="workspace-content"
          tabIndex={-1}
        >
          <WorkspacePaneContext.Provider value={{ path: workspaceEmptyPath, pane: "primary" }}>
            {renderWorkspaceRoute(workspaceEmptyPath)}
          </WorkspacePaneContext.Provider>
        </main>
      )}

      {foreground && split && (
        <>
          <WorkspaceSplitResizer
            direction={split.direction}
            ratio={split.ratio}
            onCommit={onSplitRatioChange}
          />
          <header className="workspace-split-pane__header">
            <span>
              {split.direction === "right" ? (
                <PanelRight size={14} aria-hidden="true" />
              ) : (
                <PanelBottom size={14} aria-hidden="true" />
              )}
              {workspaceNavigationItem(split.path)?.label ?? "分屏"}
            </span>
            <button
              type="button"
              aria-label="关闭分屏"
              title="关闭分屏"
              onClick={onCloseSplit}
            >
              <X size={13} aria-hidden="true" />
            </button>
          </header>
        </>
      )}
    </div>
  );
});

type WorkspaceSplitResizerProps = {
  direction: WorkspaceSplitDirection;
  onCommit: (ratio: number) => void;
  ratio: number;
};

function WorkspaceSplitResizer({
  direction,
  onCommit,
  ratio,
}: WorkspaceSplitResizerProps) {
  const cleanupRef = useRef<() => void>(() => undefined);

  useEffect(() => () => cleanupRef.current(), []);

  const handlePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!event.isPrimary || event.button !== 0) return;
    event.preventDefault();
    cleanupRef.current();

    const separator = event.currentTarget;
    const container = separator.parentElement;
    if (!container) return;

    const bounds = container.getBoundingClientRect();
    const root = document.documentElement;
    const previousCursor = root.style.cursor;
    const previousUserSelect = root.style.userSelect;
    let latestRatio = ratio;
    let animationFrame: number | null = null;

    const ratioFromPointer = (pointerEvent: PointerEvent) => {
      const availableSize = direction === "right" ? bounds.width : bounds.height;
      if (availableSize <= 0) return latestRatio;
      const pointerOffset = direction === "right"
        ? pointerEvent.clientX - bounds.left
        : pointerEvent.clientY - bounds.top;
      return normalizeWorkspaceSplitRatio((pointerOffset / availableSize) * 100);
    };

    const applyRatio = () => {
      animationFrame = null;
      container.style.setProperty("--workspace-split-ratio", `${latestRatio}%`);
      separator.setAttribute("aria-valuenow", String(Math.round(latestRatio)));
    };

    const scheduleRatio = (pointerEvent: PointerEvent) => {
      latestRatio = ratioFromPointer(pointerEvent);
      if (animationFrame === null) {
        animationFrame = window.requestAnimationFrame(applyRatio);
      }
    };

    const restoreAppearance = () => {
      if (animationFrame !== null) window.cancelAnimationFrame(animationFrame);
      root.style.cursor = previousCursor;
      root.style.userSelect = previousUserSelect;
      cleanupRef.current = () => undefined;
    };

    root.style.cursor = direction === "right" ? "col-resize" : "row-resize";
    root.style.userSelect = "none";
    const release = trackLayoutDrag(separator, event.pointerId, {
      onMove: scheduleRatio,
      onFinish: pointerEvent => {
        if (pointerEvent) latestRatio = ratioFromPointer(pointerEvent);
        restoreAppearance();
        applyRatio();
        onCommit(latestRatio);
      },
      onCancel: () => {
        latestRatio = ratio;
        restoreAppearance();
        applyRatio();
      },
    });
    cleanupRef.current = () => { restoreAppearance(); release(); };
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const decreasingKey = direction === "right" ? "ArrowLeft" : "ArrowUp";
    const increasingKey = direction === "right" ? "ArrowRight" : "ArrowDown";
    let nextRatio: number | null = null;
    if (event.key === decreasingKey) nextRatio = ratio - 2;
    if (event.key === increasingKey) nextRatio = ratio + 2;
    if (event.key === "Home") nextRatio = 25;
    if (event.key === "End") nextRatio = 75;
    if (nextRatio === null) return;
    event.preventDefault();
    onCommit(nextRatio);
  };

  return (
    <div
      className={`workspace-split-resizer workspace-split-resizer--${direction}`}
      role="separator"
      data-resize-divider="quiet"
      tabIndex={0}
      aria-label={direction === "right" ? "调整左右分屏宽度" : "调整上下分屏高度"}
      aria-orientation={direction === "right" ? "vertical" : "horizontal"}
      aria-valuemin={25}
      aria-valuemax={75}
      aria-valuenow={Math.round(ratio)}
      onKeyDown={handleKeyDown}
      onPointerDown={handlePointerDown}
    />
  );
}

type SortableWorkspaceTabProps = {
  item: NavigationItem;
  path: string;
  splitDirection: WorkspaceSplitDirection | null;
  tabCount: number;
  onActivate: () => void;
  onClose: () => void;
  onCloseOthers: () => void;
  onCloseSplit: () => void;
  onSplit: (direction: WorkspaceSplitDirection) => void;
};

function SortableWorkspaceTab({
  item,
  path,
  splitDirection,
  tabCount,
  onActivate,
  onClose,
  onCloseOthers,
  onCloseSplit,
  onSplit,
}: SortableWorkspaceTabProps) {
  const sortable = useSortableDrag({
    id: path,
    preview: { label: item.label, icon: <item.icon size={16} aria-hidden="true" /> },
  });

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          className="workspace-tab"
          ref={sortable.setNodeRef}
          data-drag-source={sortable.dragSource}
          style={sortable.style}
        >
          <Tabs.Trigger
            className="workspace-tab__select"
            data-workspace-path={path}
            value={path}
            title={item.label}
            aria-label={`${item.label}，点击切换，拖动排序`}
            ref={sortable.setActivatorNodeRef}
            {...sortable.attributes}
            {...sortable.listeners}
            onClick={(event) => {
              event.currentTarget.focus();
              onActivate();
            }}
            onMouseDown={(event) => {
              // Radix Tabs 默认在 mousedown 时切页；延后到 click，避免拖拽先触发路由重渲染。
              event.preventDefault();
            }}
          >
            <item.icon size={14} aria-hidden="true" />
            <span>{item.label}</span>
            {splitDirection === "right" && (
              <PanelRight className="workspace-tab__split-mark" size={12} aria-label="向右分屏" />
            )}
            {splitDirection === "down" && (
              <PanelBottom className="workspace-tab__split-mark" size={12} aria-label="向下分屏" />
            )}
          </Tabs.Trigger>
          <button
            className="workspace-tab__close"
            type="button"
            aria-label={`关闭${item.label}标签页`}
            title={`关闭${item.label}`}
            onClick={onClose}
          >
            <X size={13} aria-hidden="true" />
          </button>
        </div>
      </ContextMenuTrigger>
        <ContextMenuContent className="workspace-tab-menu">
          <ContextMenuItem onSelect={() => onSplit("right")}>
            <PanelRight size={14} aria-hidden="true" />
            <span>向右分屏</span>
          </ContextMenuItem>
          <ContextMenuItem onSelect={() => onSplit("down")}>
            <PanelBottom size={14} aria-hidden="true" />
            <span>向下分屏</span>
          </ContextMenuItem>
          {splitDirection && (
            <ContextMenuItem onSelect={onCloseSplit}>
              <PanelTopClose size={14} aria-hidden="true" />
              <span>关闭分屏</span>
            </ContextMenuItem>
          )}
          <ContextMenuSeparator />
          <ContextMenuItem onSelect={onClose}>
            <X size={14} aria-hidden="true" />
            <span>关闭标签页</span>
          </ContextMenuItem>
          <ContextMenuItem
            disabled={tabCount <= 1}
            onSelect={onCloseOthers}
          >
            <CopyX size={14} aria-hidden="true" />
            <span>关闭其他标签页</span>
          </ContextMenuItem>
        </ContextMenuContent>
    </ContextMenu>
  );
}
