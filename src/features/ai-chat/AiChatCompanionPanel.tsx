import {
  ChevronLeft,
  ArrowRight,
  Ellipsis,
  FileText,
  Folders,
  FolderTree,
  Globe2,
  Maximize2,
  MessageCirclePlus,
  MessageSquareText,
  Minimize2,
  Plus,
  RotateCw,
  SquareTerminal,
  Terminal,
  X,
} from "lucide-react";
import * as Tabs from "radix-ui/tabs";
import {
  type FormEvent,
  type ReactNode,
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

import {
  WebPreview,
  WebPreviewBody,
  WebPreviewNavigation,
  WebPreviewNavigationButton,
  WebPreviewUrl,
} from "../../components/ai-elements";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "../../components/ui";
import type { AiChatGroup, AiModel } from "../../lib/ipc/bindings";
import type { ReplyContextActions } from "./ReplyContextMenu";
import { AiTransientSideChat } from "./AiTransientSideChat";
import { useSideBrowser } from "./use-side-browser";
import "./project-companion.css";
import { useFileDraft, type FileDraftSlot } from "./use-file-draft";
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

const ProjectFilesTab = lazy(() => import("./ProjectFilesTab").then((module) => ({ default: module.ProjectFilesTab })));
const ProjectTerminalTab = lazy(() => import("./ProjectTerminalTab").then((module) => ({ default: module.ProjectTerminalTab })));
const ReplyFilePreview = lazy(() => import("./ReplyFilePreview"));
const tabIcons = { replyFile: FileText, browser: Globe2, chat: MessageSquareText, projectFiles: FolderTree, projectTerminal: Terminal };
const tabOptions = [
  { kind: "projectTerminal", label: "终端", Icon: SquareTerminal },
  { kind: "chat", label: "侧边聊天", Icon: MessageCirclePlus },
  { kind: "browser", label: "浏览器", Icon: Globe2 },
  { kind: "projectFiles", label: "文件", Icon: Folders },
] as const;

export function useAiChatCompanionTabs() {
  const replyDraft = useFileDraft();
  const projectDraft = useFileDraft();
  const leaveReply = replyDraft.leave;
  const [tabs, setTabs] = useState<CompanionTab[]>([]);
  const [activeTabId, setActiveTabId] = useState("");

  const openTab = useCallback((kind: CompanionTabKind, reuseExisting = false, content?: string): boolean => {
    const prepare = (tab: CompanionTab): CompanionTab => content === undefined ? tab
      : tab.kind === "browser" ? commitBrowserAddress(tab, content)
        : tab.kind === "chat" ? { ...tab, draftRequest: { id: crypto.randomUUID(), text: content } } : tab;
    if (reuseExisting || kind === "projectFiles" || kind === "projectTerminal") {
      const existing = tabs.find((tab) => tab.id === activeTabId && tab.kind === kind)
        ?? tabs.find((tab) => tab.kind === kind);
      if (existing) {
        if (content !== undefined) {
          const prepared = prepare(existing);
          setTabs((current) => current.map((tab) => tab.id === existing.id ? prepared : tab));
        }
        setActiveTabId(existing.id);
        return true;
      }
    }
    if (tabs.length >= maxCompanionTabs) return false;
    const id = `${kind}-${crypto.randomUUID()}`;
    const tab = prepare(createCompanionTab(kind, id));
    setTabs((current) => [...current, tab]);
    setActiveTabId(id);
    return true;
  }, [tabs, activeTabId]);

  const previewFile = useCallback((conversationId: string, path: string) => {
    const existing = tabs.find(tab => tab.kind === "replyFile");
    if (!existing && tabs.length >= maxCompanionTabs) return false;
    const id = existing?.id ?? crypto.randomUUID();
    const next: CompanionTab = {
      kind: "replyFile", id, conversationId, path, title: path.split("/").at(-1) || path,
    };
    const show = () => {
      setTabs(current => existing ? current.map(tab => tab.id === id ? next : tab) : [...current, next]);
      setActiveTabId(id);
    };
    if (existing && (existing.conversationId !== conversationId || existing.path !== path)) leaveReply(show);
    else show();
    return true;
  }, [tabs, leaveReply]);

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
    replyDraft, projectDraft,
    closeTab,
    openTab,
    previewFile,
    setActiveTabId,
    tabs,
    updateTab,
  };
}

type AiChatCompanionPanelProps = ReplyContextActions & {
  replyDraft: FileDraftSlot;
  projectDraft: FileDraftSlot;
  activeTabId: string;
  visible: boolean;
  expanded: boolean;
  onToggleExpanded: () => void;
  onExpandForFile: () => void;
  project: AiChatGroup | undefined;
  sidebarToggle: ReactNode;
  models: AiModel[];
  tabs: CompanionTab[];
  onActiveTabChange: (tabId: string) => void;
  onAddTab: (kind: CompanionTabKind) => void;
  onCloseTab: (tabId: string) => void;
  onUpdateTab: (tab: CompanionTab) => void;
};

export function AiChatCompanionPanel({
  replyDraft, projectDraft,
  activeTabId,
  visible,
  expanded,
  onToggleExpanded,
  onExpandForFile,
  project,
  sidebarToggle,
  models,
  tabs,
  onActiveTabChange,
  onAddTab,
  onCloseTab,
  onUpdateTab,
  fileConversationId,
  onPreviewFile,
  onAppendToComposer,
  onOpenSideBrowser,
  onAskSideChat,
}: AiChatCompanionPanelProps) {
  const hasTabs = tabs.length > 0;
  const tabListRef = useRef<HTMLDivElement>(null);
  const launcherRef = useRef<HTMLDivElement>(null);
  const focusAfterTabChange = useRef(false);

  useLayoutEffect(() => {
    if (!visible || !focusAfterTabChange.current) return;
    focusAfterTabChange.current = false;
    const target = hasTabs
      ? tabListRef.current?.querySelector<HTMLButtonElement>('[role="tab"][aria-selected="true"]')
      : launcherRef.current?.querySelector("button");
    target?.focus({ preventScroll: true });
  }, [activeTabId, hasTabs, visible]);

  useEffect(() => {
    if (!visible) return;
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
  }, [activeTabId, tabs.length, visible, expanded]);

  const addTab = (kind: CompanionTabKind) => {
    if (!hasTabs) focusAfterTabChange.current = true;
    onAddTab(kind);
  };

  const tabMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          className="ai-chat-companion__add"
          type="button"
          aria-label={hasTabs ? "添加辅助标签页" : "打开菜单"}
          title={hasTabs ? "添加标签页" : "打开菜单"}
        >
          {hasTabs ? <Plus size={16} aria-hidden="true" /> : <Ellipsis size={16} aria-hidden="true" />}
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {tabOptions.map(({ kind, label, Icon }) => (
          <DropdownMenuItem key={kind} onSelect={() => addTab(kind)}>
            <Icon size={14} aria-hidden="true" />
            {label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );

  return (
    <Tabs.Root
      className="ai-chat-companion"
      value={activeTabId}
      activationMode="manual"
      onValueChange={onActiveTabChange}
    >
      {replyDraft.dialog}{projectDraft.dialog}
      <header className="ai-chat-companion__tabs">
        {hasTabs && (
          <>
            <Tabs.List
              className="ai-chat-companion__tab-list"
              aria-label="辅助内容标签页"
              ref={tabListRef}
            >
              {tabs.map((tab) => {
                const Icon = tabIcons[tab.kind];
                return <div
                  className="ai-chat-companion__tab"
                  data-active={tab.id === activeTabId ? "true" : "false"}
                  key={tab.id}
                >
                  <Tabs.Trigger className="ai-chat-companion__tab-select" value={tab.id}>
                    {tab.kind !== "projectFiles" && <Icon size={14} aria-hidden="true" />}
                    <span title={tab.title}>{tab.title}</span>
                  </Tabs.Trigger>
                  <button
                    className="ai-chat-companion__tab-close"
                    type="button"
                    aria-label={`关闭${tab.title}标签页`}
                    title="关闭标签页"
                    onClick={() => {
                      const close = () => {
                        if (tabs.length === 1) focusAfterTabChange.current = true;
                        onCloseTab(tab.id);
                      };
                      if (tab.kind === "replyFile") replyDraft.leave(close);
                      else if (tab.kind === "projectFiles") projectDraft.leave(close);
                      else close();
                    }}
                  >
                    <X size={13} aria-hidden="true" />
                  </button>
                </div>;
              })}
            </Tabs.List>
            {tabMenu}
          </>
        )}
        <div className="ai-chat-companion__actions">
          <button
            aria-label={expanded ? "退出侧边栏全屏" : "全屏侧边栏"}
            aria-pressed={expanded}
            className="icon-button ai-chat-companion-action"
            onClick={onToggleExpanded}
            title={expanded ? "退出侧边栏全屏" : "全屏侧边栏"}
            type="button"
          >
            {expanded ? <Minimize2 size={16} aria-hidden="true" /> : <Maximize2 size={16} aria-hidden="true" />}
          </button>
          {sidebarToggle}
        </div>
      </header>

      <div className="ai-chat-companion__content">
        {!hasTabs && (
          <section className="ai-chat-companion__launcher" aria-label="打开">
            <header className="ai-chat-companion__launcher-header">
              <span>打开</span>
              {tabMenu}
            </header>
            <div className="ai-chat-companion__launcher-grid" ref={launcherRef}>
              {tabOptions.map(({ kind, label, Icon }) => (
                <button
                  className="ai-chat-companion__launcher-tile"
                  key={kind}
                  onClick={() => addTab(kind)}
                  type="button"
                >
                  <Icon aria-hidden="true" />
                  {label}
                </button>
              ))}
            </div>
          </section>
        )}
        {tabs.map((tab) => (
          <Tabs.Content
            className="ai-chat-companion__tab-content"
            forceMount
            key={tab.id}
            value={tab.id}
          >
            {tab.kind === "browser" ? (
              <BrowserTab active={visible && tab.id === activeTabId} tab={tab} onChange={onUpdateTab} />
            ) : tab.kind === "chat" ? (
              <AiTransientSideChat models={models} sessionId={tab.id}
                active={visible && tab.id === activeTabId}
                draftRequest={tab.draftRequest}
                fileConversationId={fileConversationId}
                onPreviewFile={onPreviewFile}
                onAppendToComposer={onAppendToComposer}
                onOpenSideBrowser={onOpenSideBrowser}
                onAskSideChat={onAskSideChat} />
            ) : tab.kind === "replyFile" ? (
              visible && tab.id === activeTabId && (
                <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载文件预览…</p>}>
                  <ReplyFilePreview slot={replyDraft} key={JSON.stringify([tab.conversationId, tab.path])} tab={tab} />
                </Suspense>
              )
            ) : project?.projectDirectory ? (
              <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载{tab.title}…</p>}>
                {tab.kind === "projectFiles" ? (
                  <ProjectFilesTab slot={projectDraft} key={JSON.stringify([project.id, project.projectDirectory])}
                    projectId={project.id} directory={project.projectDirectory}
                    active={visible && tab.id === activeTabId} onExpandPanel={onExpandForFile} />
                ) : (
                  <ProjectTerminalTab key={JSON.stringify([project.id, project.projectDirectory])}
                    paneId={tab.id} path={project.projectDirectory} visible={visible && tab.id === activeTabId} />
                )}
              </Suspense>
            ) : (
              <p className="ai-project-panel__message" role="status">
                {project ? "请在项目菜单中选择「设置项目目录」。" : "请先在会话列表中选择项目。"}
              </p>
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
  const browser = useSideBrowser(tab.id, active, tab.browser.currentUrl, tab.browser.reloadKey);

  const submitAddress = (event: FormEvent) => {
    event.preventDefault();
    onChange(commitBrowserAddress(tab, tab.browser.input));
  };

  return (
    <WebPreview className="ai-chat-browser" defaultUrl={tab.browser.currentUrl}>
      <WebPreviewNavigation className="ai-chat-browser__toolbar">
        <div className="ai-chat-browser__navigation" aria-label="浏览器导航">
          <WebPreviewNavigationButton
            aria-label="后退"
            disabled={!canGoBack}
            tooltip="后退"
            onClick={() => onChange(moveBrowserHistory(tab, -1))}
          >
            <ChevronLeft size={16} aria-hidden="true" />
          </WebPreviewNavigationButton>
          <WebPreviewNavigationButton
            aria-label="前进"
            disabled={!canGoForward}
            tooltip="前进"
            onClick={() => onChange(moveBrowserHistory(tab, 1))}
          >
            <ArrowRight size={16} aria-hidden="true" />
          </WebPreviewNavigationButton>
          <WebPreviewNavigationButton
            aria-label="刷新"
            disabled={!tab.browser.currentUrl}
            tooltip="刷新"
            onClick={() => onChange(reloadBrowserTab(tab))}
          >
            <RotateCw size={15} aria-hidden="true" />
          </WebPreviewNavigationButton>
        </div>
        <form className="ai-chat-browser__address" onSubmit={submitAddress}>
          <Globe2 size={14} aria-hidden="true" />
          <label className="sr-only" htmlFor={`browser-address-${tab.id}`}>网址</label>
          <WebPreviewUrl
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
      </WebPreviewNavigation>
      {tab.browser.error && (
        <p className="ai-chat-browser__error" role="alert">{tab.browser.error}</p>
      )}
      {tab.browser.currentUrl ? (
        <WebPreviewBody ref={browser.host} aria-label={`${tab.title}网页预览`}>
          {browser.error && <p className="ai-chat-browser__error" role="alert">{browser.error}</p>}
          {!browser.desktop && <div className="ai-chat-browser__empty">
            <a href={tab.browser.currentUrl} target="_blank" rel="noreferrer">在浏览器中打开 {tab.title}</a>
          </div>}
        </WebPreviewBody>
      ) : (
        <div className="ai-chat-browser__viewport">
          <div className="ai-chat-browser__empty">
            <Globe2 size={32} aria-hidden="true" />
            <strong>开始浏览</strong>
            <span>输入 URL 以打开页面</span>
          </div>
        </div>
      )}
    </WebPreview>
  );
}
