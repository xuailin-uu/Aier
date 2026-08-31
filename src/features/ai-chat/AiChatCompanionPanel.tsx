import { isTauri } from "@tauri-apps/api/core";
import { LogicalPosition, LogicalSize } from "@tauri-apps/api/dpi";
import { Webview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ArrowLeft,
  ArrowRight,
  Globe2,
  MessageSquareText,
  Plus,
  RotateCw,
  X,
} from "lucide-react";
import * as Tabs from "radix-ui/tabs";
import {
  type FormEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "../../components/ui";
import type { AiModel } from "../../lib/ipc/bindings";
import { AiTransientSideChat } from "./AiTransientSideChat";
import {
  commitBrowserAddress,
  createCompanionTab,
  maxCompanionTabs,
  moveBrowserHistory,
  reloadBrowserTab,
  updateBrowserInput,
  type BrowserCompanionTab,
  type CompanionTab,
  type CompanionTabKind,
} from "./companion-panel-model";

export function useAiChatCompanionTabs() {
  const [tabs, setTabs] = useState<CompanionTab[]>([]);
  const [activeTabId, setActiveTabId] = useState("");

  const openTab = useCallback((kind: CompanionTabKind, reuseExisting = false): boolean => {
    if (reuseExisting) {
      const existing = tabs.find((tab) => tab.kind === kind);
      if (existing) {
        setActiveTabId(existing.id);
        return true;
      }
    }
    if (tabs.length >= maxCompanionTabs) return false;
    const id = `${kind}-${crypto.randomUUID()}`;
    const tab = createCompanionTab(kind, id);
    setTabs((current) => [...current, tab]);
    setActiveTabId(id);
    return true;
  }, [tabs]);

  const closeTab = useCallback((tabId: string) => {
    setTabs((current) => {
      const index = current.findIndex((tab) => tab.id === tabId);
      if (index < 0) return current;
      const next = current.filter((tab) => tab.id !== tabId);
      setActiveTabId((activeId) => activeId === tabId
        ? next[Math.min(index, next.length - 1)]?.id ?? ""
        : activeId);
      return next;
    });
  }, []);

  const updateTab = useCallback((updated: CompanionTab) => {
    setTabs((current) => current.map((tab) => tab.id === updated.id ? updated : tab));
  }, []);

  return {
    activeTabId,
    closeTab,
    openTab,
    setActiveTabId,
    tabs,
    updateTab,
  };
}

type AiChatCompanionPanelProps = {
  activeTabId: string;
  models: AiModel[];
  tabs: CompanionTab[];
  onActiveTabChange: (tabId: string) => void;
  onAddTab: (kind: CompanionTabKind) => void;
  onCloseTab: (tabId: string) => void;
  onUpdateTab: (tab: CompanionTab) => void;
};

const browserWebviewCreationTimeoutMs = 10_000;

type PendingBrowserBounds = {
  height: number;
  visible: boolean;
  webview: Webview;
  width: number;
  x: number;
  y: number;
};

function browserWebviewLabel(tabId: string): string {
  const safeId = tabId.replace(/[^a-zA-Z0-9\-/:_]/g, "-");
  return `ai-browser-${safeId}`;
}

function browserRuntimeError(error: unknown): string {
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  return "未知错误";
}

function waitForBrowserWebview(webview: Webview): Promise<void> {
  return new Promise((resolve, reject) => {
    let settled = false;
    const unlistenPromises: Array<Promise<() => void>> = [];
    const releaseListeners = () => {
      void Promise.all(unlistenPromises).then((unlisteners) => {
        unlisteners.forEach((unlisten) => unlisten());
      });
    };
    const finish = (callback: () => void) => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timeout);
      releaseListeners();
      callback();
    };
    const timeout = window.setTimeout(() => {
      finish(() => reject(new Error("创建浏览器视图超时")));
    }, browserWebviewCreationTimeoutMs);
    unlistenPromises.push(webview.once("tauri://created", () => finish(resolve)));
    unlistenPromises.push(webview.once<unknown>("tauri://error", (event) => {
      finish(() => reject(new Error(browserRuntimeError(event.payload))));
    }));
  });
}

export function AiChatCompanionPanel({
  activeTabId,
  models,
  tabs,
  onActiveTabChange,
  onAddTab,
  onCloseTab,
  onUpdateTab,
}: AiChatCompanionPanelProps) {
  const tabListRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const frame = window.requestAnimationFrame(() => {
      const list = tabListRef.current;
      const activeTab = list?.querySelector<HTMLElement>('[data-active="true"]');
      if (!list || !activeTab) return;
      const activeLeft = activeTab.offsetLeft;
      const activeRight = activeLeft + activeTab.offsetWidth;
      if (activeLeft < list.scrollLeft) {
        list.scrollLeft = activeLeft;
      } else if (activeRight > list.scrollLeft + list.clientWidth) {
        list.scrollLeft = activeRight - list.clientWidth;
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [activeTabId, tabs.length]);

  return (
    <Tabs.Root
      className="ai-chat-companion"
      value={activeTabId}
      activationMode="manual"
      onValueChange={onActiveTabChange}
    >
      <header className="ai-chat-companion__tabs">
        <Tabs.List
          className="ai-chat-companion__tab-list"
          aria-label="辅助内容标签页"
          ref={tabListRef}
        >
          {tabs.map((tab) => (
            <div
              className="ai-chat-companion__tab"
              data-active={tab.id === activeTabId ? "true" : "false"}
              key={tab.id}
            >
              <Tabs.Trigger className="ai-chat-companion__tab-select" value={tab.id}>
                {tab.kind === "browser" ? (
                  <Globe2 size={14} aria-hidden="true" />
                ) : (
                  <MessageSquareText size={14} aria-hidden="true" />
                )}
                <span title={tab.title}>{tab.title}</span>
              </Tabs.Trigger>
              <button
                className="ai-chat-companion__tab-close"
                type="button"
                aria-label={`关闭${tab.title}标签页`}
                title="关闭标签页"
                onClick={() => onCloseTab(tab.id)}
              >
                <X size={13} aria-hidden="true" />
              </button>
            </div>
          ))}
        </Tabs.List>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              className="ai-chat-companion__add"
              type="button"
              aria-label="添加辅助标签页"
              title="添加标签页"
            >
              <Plus size={16} aria-hidden="true" />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onSelect={() => onAddTab("browser")}>
              <Globe2 size={14} aria-hidden="true" />
              浏览器
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => onAddTab("chat")}>
              <MessageSquareText size={14} aria-hidden="true" />
              侧边聊天
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </header>

      <div className="ai-chat-companion__content">
        {tabs.map((tab) => (
          <Tabs.Content
            className="ai-chat-companion__tab-content"
            forceMount
            key={tab.id}
            value={tab.id}
          >
            {tab.kind === "browser" ? (
              <BrowserTab
                active={tab.id === activeTabId}
                tab={tab}
                onChange={onUpdateTab}
              />
            ) : (
              <AiTransientSideChat models={models} sessionId={tab.id} />
            )}
          </Tabs.Content>
        ))}
      </div>
    </Tabs.Root>
  );
}

function BrowserTab({
  active,
  tab,
  onChange,
}: {
  active: boolean;
  tab: BrowserCompanionTab;
  onChange: (tab: CompanionTab) => void;
}) {
  const canGoBack = tab.browser.historyIndex > 0;
  const canGoForward = tab.browser.historyIndex < tab.browser.history.length - 1;
  const desktopRuntime = isTauri();
  const webviewLabel = browserWebviewLabel(tab.id);
  const viewportRef = useRef<HTMLDivElement>(null);
  const browserWebviewRef = useRef<Webview | null>(null);
  const lifecycleQueueRef = useRef<Promise<void>>(Promise.resolve());
  const navigationRevisionRef = useRef(0);
  const loadedNavigationKeyRef = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const activeRef = useRef(active);
  const boundsFrameRef = useRef<number | null>(null);
  const boundsRunningRef = useRef(false);
  const pendingBoundsRef = useRef<PendingBrowserBounds | null>(null);
  const [nativeStatus, setNativeStatus] = useState<"idle" | "loading" | "ready" | "error">("idle");
  const [nativeError, setNativeError] = useState<string | null>(null);

  const enqueueLifecycle = useCallback((operation: () => Promise<void>): Promise<void> => {
    const next = lifecycleQueueRef.current
      .catch(() => undefined)
      .then(operation);
    lifecycleQueueRef.current = next;
    return next;
  }, []);

  const failCurrentWebview = useCallback(async (webview: Webview, error: unknown) => {
    if (browserWebviewRef.current !== webview) return;
    browserWebviewRef.current = null;
    loadedNavigationKeyRef.current = null;
    pendingBoundsRef.current = null;
    await webview.close().catch(() => undefined);
    if (mountedRef.current) {
      setNativeStatus("error");
      setNativeError(`无法显示网页：${browserRuntimeError(error)}`);
    }
  }, []);

  const flushPendingBounds: () => void = useCallback(() => {
    if (boundsRunningRef.current) return;
    boundsRunningRef.current = true;
    void (async () => {
      try {
        while (pendingBoundsRef.current) {
          const request = pendingBoundsRef.current;
          pendingBoundsRef.current = null;
          if (browserWebviewRef.current !== request.webview) continue;
          try {
            if (!request.visible) {
              await request.webview.hide();
              continue;
            }
            await request.webview.setPosition(new LogicalPosition(request.x, request.y));
            await request.webview.setSize(new LogicalSize(request.width, request.height));
            if (activeRef.current && browserWebviewRef.current === request.webview) {
              await request.webview.show();
            } else {
              await request.webview.hide();
            }
          } catch (error) {
            await failCurrentWebview(request.webview, error);
          }
        }
      } finally {
        boundsRunningRef.current = false;
        if (pendingBoundsRef.current) flushPendingBounds();
      }
    })();
  }, [failCurrentWebview]);

  const requestBoundsSync = useCallback(() => {
    const webview = browserWebviewRef.current;
    const viewport = viewportRef.current;
    if (!desktopRuntime || !webview || !viewport) return;
    const rect = viewport.getBoundingClientRect();
    const width = Math.round(rect.width);
    const height = Math.round(rect.height);
    pendingBoundsRef.current = {
      height: Math.max(1, height),
      visible: activeRef.current && width > 0 && height > 0,
      webview,
      width: Math.max(1, width),
      x: Math.round(rect.left),
      y: Math.round(rect.top),
    };
    flushPendingBounds();
  }, [desktopRuntime, flushPendingBounds]);

  const scheduleBoundsSync = useCallback(() => {
    if (!desktopRuntime) return;
    if (boundsFrameRef.current !== null) {
      window.cancelAnimationFrame(boundsFrameRef.current);
    }
    boundsFrameRef.current = window.requestAnimationFrame(() => {
      boundsFrameRef.current = null;
      requestBoundsSync();
    });
  }, [desktopRuntime, requestBoundsSync]);

  useLayoutEffect(() => {
    activeRef.current = active;
    scheduleBoundsSync();
  }, [active, scheduleBoundsSync]);

  useLayoutEffect(() => {
    const viewport = viewportRef.current;
    if (!desktopRuntime || !viewport) return;
    const observer = new ResizeObserver(scheduleBoundsSync);
    observer.observe(viewport);
    scheduleBoundsSync();
    return () => {
      observer.disconnect();
      if (boundsFrameRef.current !== null) {
        window.cancelAnimationFrame(boundsFrameRef.current);
        boundsFrameRef.current = null;
      }
    };
  }, [desktopRuntime, scheduleBoundsSync]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      activeRef.current = false;
      navigationRevisionRef.current += 1;
      pendingBoundsRef.current = null;
      if (boundsFrameRef.current !== null) {
        window.cancelAnimationFrame(boundsFrameRef.current);
        boundsFrameRef.current = null;
      }
      void enqueueLifecycle(async () => {
        const webview = browserWebviewRef.current;
        browserWebviewRef.current = null;
        loadedNavigationKeyRef.current = null;
        if (webview) await webview.close();
      }).catch(() => undefined);
    };
  }, [enqueueLifecycle]);

  useEffect(() => {
    const revision = navigationRevisionRef.current + 1;
    navigationRevisionRef.current = revision;
    setNativeError(null);

    if (!desktopRuntime) {
      setNativeStatus(tab.browser.currentUrl ? "error" : "idle");
      return;
    }

    if (!tab.browser.currentUrl) {
      setNativeStatus("idle");
      void enqueueLifecycle(async () => {
        const webview = browserWebviewRef.current;
        browserWebviewRef.current = null;
        loadedNavigationKeyRef.current = null;
        if (webview) await webview.close();
      }).catch((error) => {
        if (mountedRef.current && navigationRevisionRef.current === revision) {
          setNativeStatus("error");
          setNativeError(`无法关闭浏览器视图：${browserRuntimeError(error)}`);
        }
      });
      return;
    }

    if (!active) return;
    const navigationKey = `${tab.browser.currentUrl}:${tab.browser.reloadKey}`;
    if (
      browserWebviewRef.current
      && loadedNavigationKeyRef.current === navigationKey
    ) {
      setNativeStatus("ready");
      scheduleBoundsSync();
      return;
    }
    setNativeStatus("loading");

    void enqueueLifecycle(async () => {
      const previous = browserWebviewRef.current;
      browserWebviewRef.current = null;
      loadedNavigationKeyRef.current = null;
      pendingBoundsRef.current = null;
      if (previous) await previous.close();
      if (!mountedRef.current || navigationRevisionRef.current !== revision) return;

      const viewport = viewportRef.current;
      if (!viewport) throw new Error("浏览器容器不可用");
      const rect = viewport.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) throw new Error("浏览器容器尺寸无效");

      const webview = new Webview(getCurrentWindow(), webviewLabel, {
        dragDropEnabled: false,
        focus: false,
        height: Math.max(1, Math.round(rect.height)),
        url: tab.browser.currentUrl,
        width: Math.max(1, Math.round(rect.width)),
        x: Math.round(rect.left),
        y: Math.round(rect.top),
      });
      browserWebviewRef.current = webview;
      try {
        await waitForBrowserWebview(webview);
      } catch (error) {
        if (browserWebviewRef.current === webview) browserWebviewRef.current = null;
        await webview.close().catch(() => undefined);
        throw error;
      }
      if (!mountedRef.current || navigationRevisionRef.current !== revision) {
        if (browserWebviewRef.current === webview) browserWebviewRef.current = null;
        await webview.close();
        return;
      }
      loadedNavigationKeyRef.current = navigationKey;
      setNativeStatus("ready");
      scheduleBoundsSync();
    }).catch((error) => {
      if (mountedRef.current && navigationRevisionRef.current === revision) {
        setNativeStatus("error");
        setNativeError(`无法打开网页：${browserRuntimeError(error)}`);
      }
    });

    return () => {
      if (navigationRevisionRef.current === revision) {
        navigationRevisionRef.current += 1;
      }
    };
  }, [
    active,
    desktopRuntime,
    enqueueLifecycle,
    scheduleBoundsSync,
    tab.browser.currentUrl,
    tab.browser.reloadKey,
    webviewLabel,
  ]);

  const submitAddress = (event: FormEvent) => {
    event.preventDefault();
    onChange(commitBrowserAddress(tab, tab.browser.input));
  };

  return (
    <section className="ai-chat-browser" aria-label={tab.title}>
      <div className="ai-chat-browser__toolbar">
        <div className="ai-chat-browser__navigation" aria-label="浏览器导航">
          <button
            type="button"
            aria-label="后退"
            title="后退"
            disabled={!canGoBack}
            onClick={() => onChange(moveBrowserHistory(tab, -1))}
          >
            <ArrowLeft size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label="前进"
            title="前进"
            disabled={!canGoForward}
            onClick={() => onChange(moveBrowserHistory(tab, 1))}
          >
            <ArrowRight size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label="刷新"
            title="刷新"
            disabled={!tab.browser.currentUrl}
            onClick={() => onChange(reloadBrowserTab(tab))}
          >
            <RotateCw size={15} aria-hidden="true" />
          </button>
        </div>
        <form className="ai-chat-browser__address" onSubmit={submitAddress}>
          <Globe2 size={14} aria-hidden="true" />
          <label className="sr-only" htmlFor={`browser-address-${tab.id}`}>网址</label>
          <input
            id={`browser-address-${tab.id}`}
            value={tab.browser.input}
            placeholder="输入 URL"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            aria-invalid={Boolean(tab.browser.error)}
            onChange={(event) => onChange(updateBrowserInput(tab, event.target.value))}
            onFocus={(event) => event.currentTarget.select()}
          />
        </form>
      </div>
      {tab.browser.error && (
        <p className="ai-chat-browser__error" role="alert">{tab.browser.error}</p>
      )}
      <div className="ai-chat-browser__viewport" ref={viewportRef}>
        {tab.browser.currentUrl ? !desktopRuntime ? (
          <div className="ai-chat-browser__native-status" role="status">
            <Globe2 size={28} aria-hidden="true" />
            <strong>桌面浏览器不可用</strong>
            <span>请在 Tauri 桌面应用中打开侧边浏览器。</span>
          </div>
        ) : nativeStatus === "error" ? (
          <div className="ai-chat-browser__native-status" role="alert">
            <Globe2 size={28} aria-hidden="true" />
            <strong>网页打开失败</strong>
            <span>{nativeError ?? "请检查地址后重试。"}</span>
          </div>
        ) : (
          <div className="ai-chat-browser__native-status" role="status">
            <Globe2 size={28} aria-hidden="true" />
            <span>{nativeStatus === "ready" ? "网页已加载" : "正在打开网页…"}</span>
          </div>
        ) : (
          <div className="ai-chat-browser__empty">
            <Globe2 size={32} aria-hidden="true" />
            <strong>开始浏览</strong>
            <span>输入 URL 以打开页面</span>
          </div>
        )}
      </div>
    </section>
  );
}
