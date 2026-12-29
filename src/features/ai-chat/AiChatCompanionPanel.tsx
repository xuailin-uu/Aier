import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { MoreTabs, useTabOverflow } from "../../components/ui/TabOverflow";
import {
  ChevronLeft,
  ArrowRight,
  Bot,
  BookOpen,
  FileText,
  Folders,
  FolderTree,
  Globe2,
  List,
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
import type { AiChatGroup, AiChatMessage, AiModel, SideBrowserLocation } from "../../lib/ipc/bindings";
import { toast } from "sonner";
import { errorMessage } from "../local-terminal/ipc";
import type { ReplyContextActions } from "./ReplyContextMenu";
import { AiTransientSideChat } from "./AiTransientSideChat";
import { KnowledgeEvidencePanel, type OpenKnowledge } from "./KnowledgeEvidence";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { SourceIcon, WebSourceList, type Citation } from "./WebSearchSources";
import { useSideBrowser } from "./use-side-browser";
import type { SideSessions } from "./chat-view";
import "./project-companion.css";
import { useFileDraft, type FileDraftSlot } from "./use-file-draft";
import {
  acceptBrowserLocation,
  addCompanionTab,
  commitBrowserAddress,
  emptyCompanionTab,
  createCompanionTab,
  moveBrowserHistory,
  reloadBrowserTab,
  removeCompanionTab,
  updateBrowserInput,
  type BrowserCompanionTab,
  type CompanionTab,
  type CompanionTabs,
  type CompanionTabKind,
  type SummaryTarget,
} from "./companion-panel-model";

const ProjectFilesTab = lazy(() => import("./ProjectFilesTab").then((module) => ({ default: module.ProjectFilesTab })));
const ProjectTerminalTab = lazy(() => import("./ProjectTerminalTab").then((module) => ({ default: module.ProjectTerminalTab })));
const ReplyFilePreview = lazy(() => import("./ReplyFilePreview"));
const ArtifactPreview = lazy(() => import("./ChatArtifacts").then(module => ({ default: module.ArtifactPreview })));
const SubagentExecution = lazy(() => import("./AgentThinking").then(module => ({ default: module.SubagentExecution })));
const tabIcons = { knowledge: BookOpen, artifact: FileText, new: Plus, sources: List, subagent: Bot, replyFile: FileText, browser: Globe2, chat: MessageSquareText, projectFiles: FolderTree, projectTerminal: Terminal };
const tabOptions = [
  { kind: "projectTerminal", label: "终端", Icon: SquareTerminal },
  { kind: "chat", label: "侧边聊天", Icon: MessageCirclePlus },
  { kind: "browser", label: "浏览器", Icon: Globe2 },
  { kind: "projectFiles", label: "文件", Icon: Folders },
] as const;

const newTabId = () => `browser-${crypto.randomUUID()}`;

export function useAiChatCompanionTabs(sideSessions: SideSessions) {
  const replyDraft = useFileDraft();
  const projectDraft = useFileDraft();
  const [state, setState] = useState<CompanionTabs>(() => {
    const restored = sideSessions.restore();
    if (restored) return restored;
    const tab = emptyCompanionTab(newTabId());
    return { tabs: [tab], activeTabId: tab.id };
  });
  const current = useRef(state);
  const update = useCallback((next: CompanionTabs) => {
    current.current = next;
    setState(next);
  }, []);
  const add = useCallback((create: (id: string) => CompanionTab, fillEmpty = true) => {
    update(addCompanionTab(current.current, create, newTabId, fillEmpty));
  }, [update]);

  const openTab = useCallback((kind: CompanionTabKind | "new", content?: string, project?: AiChatGroup) => {
    return add(id => {
      if (kind === "new") return emptyCompanionTab(id);
      const directory = project?.projectDirectory;
      const tab = createCompanionTab(kind, id, project && directory ? { id: project.id, directory } : undefined);
      if (content === undefined) return tab;
      if (tab.kind === "browser") return commitBrowserAddress(tab, content);
      if (tab.kind === "chat") return { ...tab, draftRequest: { id: crypto.randomUUID(), text: content } };
      return tab;
    }, kind !== "new");
  }, [add]);
  const previewFile = useCallback((conversationId: string, path: string) =>
    add(id => ({ kind: "replyFile", id, conversationId, path, title: path.split("/").at(-1) || path })), [add]);
  const openSummaryItem = useCallback((target: SummaryTarget) =>
    target.kind === "browser" ? openTab("browser", target.url) : add(id => ({ ...target, id })), [add, openTab]);
  const showSources = useCallback((sources: readonly Citation[]) =>
    add(id => ({ kind: "sources", id, title: "网页来源", sources })), [add]);
  const showKnowledge = useCallback<OpenKnowledge>(knowledge => {
    const existing = current.current.tabs.find(tab => tab.kind === "knowledge");
    if (!existing) return add(id => ({ kind: "knowledge", id, title: "知识库证据", knowledge }));
    update({
      tabs: current.current.tabs.map(tab => tab.id === existing.id ? { ...existing, knowledge } : tab),
      activeTabId: existing.id,
    });
  }, [add, update]);
  const closeTab = useCallback((tabId: string) => update(removeCompanionTab(current.current, tabId, newTabId)), [update]);
  const setActiveTabId = useCallback((tabId: string) => update({ ...current.current, activeTabId: tabId }), [update]);
  const updateTab = useCallback((updated: CompanionTab) => {
    const snapshot = current.current;
    update({ ...snapshot, tabs: snapshot.tabs.map(tab => tab.id === updated.id ? updated : tab) });
  }, [update]);

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const listening = listen<SideBrowserLocation>("ai-side-browser-location", ({ payload }) => {
      if (disposed) return;
      const snapshot = current.current;
      const tab = snapshot.tabs.find(item => item.id === payload.tabId);
      if (!tab || tab.kind !== "browser") return;
      const location = acceptBrowserLocation(tab, payload);
      if (location !== tab) updateTab(location);
    });
    void listening.catch(() => undefined);
    return () => {
      disposed = true;
      void listening.then(unlisten => unlisten()).catch(() => undefined);
    };
  }, [updateTab]);

  return { ...state, replyDraft, projectDraft, closeTab, openTab, previewFile, openSummaryItem,
    showSources, showKnowledge, setActiveTabId, updateTab };
}

type AiChatCompanionPanelProps = ReplyContextActions & {
  sideSessions: SideSessions;
  replyDraft: FileDraftSlot;
  projectDraft: FileDraftSlot;
  activeTabId: string;
  messages: readonly AiChatMessage[];
  visible: boolean;
  expanded: boolean;
  onToggleExpanded: () => void;
  onExpandForFile: () => void;
  onOpenKnowledge: OpenKnowledge;
  project: AiChatGroup | undefined;
  sidebarToggle: ReactNode;
  models: AiModel[];
  tabs: CompanionTab[];
  onActiveTabChange: (tabId: string) => void;
  onAddTab: (kind: CompanionTabKind | "new") => void;
  onCloseTab: (tabId: string) => void;
  onUpdateTab: (tab: CompanionTab) => void;
};

export function AiChatCompanionPanel({
  sideSessions,
  replyDraft, projectDraft,
  activeTabId,
  messages,
  visible,
  expanded,
  onToggleExpanded,
  onExpandForFile,
  onOpenKnowledge,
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
  const { strip, visible: visibleTabs, hidden: hiddenTabs } = useTabOverflow(tabs, activeTabId, tab => tab.id);
  const tabListRef = useRef<HTMLDivElement>(null);
  const focusAfterTabChange = useRef(false);

  useLayoutEffect(() => {
    if (!visible || !focusAfterTabChange.current) return;
    focusAfterTabChange.current = false;
    const target = tabListRef.current?.querySelector<HTMLButtonElement>('[role="tab"][aria-selected="true"]');
    target?.focus({ preventScroll: true });
  }, [activeTabId, tabs, visible]);

  const addTab = (kind: CompanionTabKind) => {
    focusAfterTabChange.current = true;
    onAddTab(kind);
  };

  const tabMenu = (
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
        <DropdownMenuItem onSelect={() => onAddTab("new")}>
          <Plus size={14} aria-hidden="true" />
          新标签页
        </DropdownMenuItem>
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
        <div ref={strip} className="tab-strip"><Tabs.List
          className="ai-chat-companion__tab-list"
          aria-label="辅助内容标签页"
          ref={tabListRef}
        >
          {visibleTabs.map((tab) => {
            const Icon = tabIcons[tab.kind];
            return <div
              className="ai-chat-companion__tab"
              data-active={tab.id === activeTabId ? "true" : "false"}
              key={tab.id}
            >
              <Tabs.Trigger className="ai-chat-companion__tab-select" value={tab.id}>
                {tab.kind === "browser" ? <BrowserSiteIcon tab={tab} />
                  : tab.kind !== "projectFiles" && <Icon size={14} aria-hidden="true" />}
                <span title={stripUserSkillPrefix(tab.title)}>{stripUserSkillPrefix(tab.title)}</span>
              </Tabs.Trigger>
              <button
                className="ai-chat-companion__tab-close"
                type="button"
                aria-label={`关闭${stripUserSkillPrefix(tab.title)}标签页`}
                title="关闭标签页"
                onClick={() => {
                  const close = () => {
                    if (tabs.length === 1) focusAfterTabChange.current = true;
                    onCloseTab(tab.id);
                  };
                  if (tab.kind === "replyFile") replyDraft.leave(close, tab.id);
                  else if (tab.kind === "projectFiles") projectDraft.leave(close, key => key.startsWith(tab.id + ":"));
                  else close();
                }}
              >
                <X size={13} aria-hidden="true" />
              </button>
            </div>;
          })}
        </Tabs.List>
          <MoreTabs tabs={hiddenTabs} getKey={tab => tab.id} label="更多辅助标签"
            render={tab => <span>{stripUserSkillPrefix(tab.title)}</span>} onSelect={tab => onActiveTabChange(tab.id)} />
        </div>
        {tabMenu}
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
        {tabs.map((tab) => {
          // Empty launchers have no drafts or running sessions to keep mounted.
          if (tab.kind === "new" && tab.id !== activeTabId) return null;
          const subagentMessage = tab.kind === "subagent"
            ? messages.find(message => message.id === tab.message.id && message.conversationId === tab.message.conversationId) ?? tab.message
            : undefined;
          const projectTarget = (tab.kind === "projectFiles" || tab.kind === "projectTerminal")
            ? tab.project ?? (project?.projectDirectory ? { id: project.id, directory: project.projectDirectory } : undefined)
            : undefined;
          return <Tabs.Content
            className="ai-chat-companion__tab-content"
            forceMount
            key={tab.id}
            value={tab.id}
          >
            {tab.kind === "new" ? (
              <section className="ai-chat-companion__launcher" aria-label="打开">
                <div className="ai-chat-companion__launcher-grid">
                  {tabOptions.map(({ kind, label, Icon }) => (
                    <button className="ai-chat-companion__launcher-tile" key={kind}
                      onClick={() => addTab(kind)} type="button">
                      <Icon aria-hidden="true" />{label}
                    </button>
                  ))}
                </div>
              </section>
            ) : tab.kind === "knowledge" ? (
              visible && tab.id === activeTabId && <KnowledgeEvidencePanel knowledge={tab.knowledge}
                onChange={knowledge => onUpdateTab({ ...tab, knowledge })} />
            ) : tab.kind === "sources" ? (
              visible && tab.id === activeTabId && <div className="ai-chat-companion__sources">
                <WebSourceList layout="sidebar" sources={tab.sources} onOpen={url => {
                  try { onOpenSideBrowser?.(url); } catch (error) { toast.warning(errorMessage(error)); }
                }} />
              </div>
            ) : tab.kind === "browser" ? (
              <BrowserTab active={visible && tab.id === activeTabId} tab={tab} onChange={onUpdateTab} />
            ) : tab.kind === "chat" ? (
              <AiTransientSideChat models={models} sessionId={tab.id} sideSessions={sideSessions}
                onOpenKnowledge={onOpenKnowledge}
                active={visible && tab.id === activeTabId}
                draftRequest={tab.draftRequest}
                fileConversationId={fileConversationId}
                onPreviewFile={onPreviewFile}
                onAppendToComposer={onAppendToComposer}
                onOpenSideBrowser={onOpenSideBrowser}
                onAskSideChat={onAskSideChat} />
            ) : tab.kind === "subagent" ? (
              visible && tab.id === activeTabId && subagentMessage && (
                <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载执行过程…</p>}>
                  <SubagentExecution key={tab.callId} calls={subagentMessage.toolCalls}
                    status={subagentMessage.status} callId={tab.callId}
                    conversationId={subagentMessage.conversationId} messages={messages}
                    archived={tab.receipts ?? []} />
                </Suspense>
              )
            ) : tab.kind === "artifact" ? (
              visible && tab.id === activeTabId && (
                <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载产物…</p>}>
                  <ArtifactPreview item={tab.item} />
                </Suspense>
              )
            ) : tab.kind === "replyFile" ? (
              visible && tab.id === activeTabId && (
                <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载文件预览…</p>}>
                  <ReplyFilePreview slot={replyDraft.forKey(tab.id)} key={JSON.stringify([tab.conversationId, tab.path])} tab={tab} />
                </Suspense>
              )
            ) : projectTarget ? (
              <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载{tab.title}…</p>}>
                {tab.kind === "projectFiles" ? (
                  <ProjectFilesTab slot={projectDraft} paneId={tab.id} key={JSON.stringify([projectTarget.id, projectTarget.directory])}
                    projectId={projectTarget.id} directory={projectTarget.directory}
                    active={visible && tab.id === activeTabId} onExpandPanel={onExpandForFile} />
                ) : (
                  <ProjectTerminalTab key={JSON.stringify([projectTarget.id, projectTarget.directory])}
                    paneId={tab.id} path={projectTarget.directory} visible={visible && tab.id === activeTabId} />
                )}
              </Suspense>
            ) : (
              <p className="ai-project-panel__message" role="status">
                {project ? "请在项目菜单中选择「设置项目目录」。" : "请先在会话列表中选择项目。"}
              </p>
            )}
          </Tabs.Content>;
        })}
      </div>
    </Tabs.Root>
  );
}

function BrowserSiteIcon({ tab }: { tab: BrowserCompanionTab }) {
  const url = tab.browser.actualUrl ?? tab.browser.currentUrl;
  return <SourceIcon key={url} url={url ? new URL(url).origin : ""} size={14} />;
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
          <BrowserSiteIcon tab={tab} />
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
          {!browser.desktop && <div className="empty-panel empty-panel--fill">
            <a href={tab.browser.currentUrl} target="_blank" rel="noreferrer">在浏览器中打开 {tab.title}</a>
          </div>}
        </WebPreviewBody>
      ) : (
        <div className="ai-chat-browser__viewport">
          <div className="empty-panel empty-panel--fill">
            <Globe2 size={32} aria-hidden="true" />
            <strong>开始浏览</strong>
            <span>输入 URL 以打开页面</span>
          </div>
        </div>
      )}
    </WebPreview>
  );
}
