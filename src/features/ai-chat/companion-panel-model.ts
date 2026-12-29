import type { AiChatMessage, AiKnowledgeTab, SideBrowserLocation } from "../../lib/ipc/bindings";
import type { ChatArtifact } from "./chat-artifacts";
import type { Citation } from "./WebSearchSources";
import { replyLinkUrl } from "./message-context-actions";

export type CompanionTabKind = "browser" | "chat" | "projectFiles" | "projectTerminal";

export type BrowserTabState = {
  input: string;
  currentUrl: string;
  actualUrl?: string | undefined;
  history: string[];
  historyIndex: number;
  reloadKey: number;
  error: string | null;
};

export type BrowserCompanionTab = {
  id: string;
  kind: "browser";
  title: string;
  browser: BrowserTabState;
};

export type ChatDraftRequest = { id: string; text: string };

export type ChatCompanionTab = {
  id: string;
  kind: "chat";
  title: string;
  draftRequest?: ChatDraftRequest;
};

export type EmptyCompanionTab = { id: string; kind: "new"; title: string };
export type SourcesCompanionTab = { id: string; kind: "sources"; title: string; sources: readonly Citation[] };
export type KnowledgeCompanionTab = { id: string; kind: "knowledge"; title: string; knowledge: AiKnowledgeTab };
export type CompanionProject = { id: string; directory: string };
type ProjectCompanionTab = {
  id: string;
  kind: "projectFiles" | "projectTerminal";
  title: string;
  project?: CompanionProject | undefined;
};

export type ReplyFileTab = {
  id: string;
  kind: "replyFile";
  title: string;
  conversationId: string;
  path: string;
};

type ArtifactTab = { id: string; kind: "artifact"; title: string; item: ChatArtifact };

type SubagentCompanionTab = {
  id: string;
  kind: "subagent";
  title: string;
  message: Pick<AiChatMessage, "id" | "conversationId" | "status" | "toolCalls">;
  callId: string;
  receipts?: AiChatMessage["toolCalls"];
};

export type SummaryTarget = Omit<ArtifactTab, "id"> | Omit<SubagentCompanionTab, "id"> | { kind: "browser"; url: string };

export type CompanionTab = ArtifactTab | EmptyCompanionTab | BrowserCompanionTab | ChatCompanionTab
  | ProjectCompanionTab | ReplyFileTab | SubagentCompanionTab | SourcesCompanionTab | KnowledgeCompanionTab;

export type CompanionTabs = { tabs: CompanionTab[]; activeTabId: string };

export function emptyCompanionTab(id: string): EmptyCompanionTab {
  return { id, kind: "new", title: "新标签页" };
}

export function addCompanionTab(
  state: CompanionTabs,
  create: (id: string) => CompanionTab,
  newId: () => string,
  fillEmpty = true,
): CompanionTabs {
  const empty = fillEmpty && state.tabs.find(tab => tab.kind === "new" && tab.id === state.activeTabId);
  const id = empty ? empty.id : newId();
  const tab = create(id);
  return { tabs: empty ? state.tabs.map(item => item.id === id ? tab : item) : [...state.tabs, tab], activeTabId: id };
}

export function removeCompanionTab(state: CompanionTabs, id: string, newId: () => string): CompanionTabs {
  const index = state.tabs.findIndex(tab => tab.id === id);
  if (index < 0) return state;
  const tabs = state.tabs.filter(tab => tab.id !== id);
  if (!tabs.length) {
    const empty = emptyCompanionTab(newId());
    return { tabs: [empty], activeTabId: empty.id };
  }
  return { tabs, activeTabId: state.activeTabId === id ? tabs[Math.min(index, tabs.length - 1)]!.id : state.activeTabId };
}

export const browserHistoryLimit = 50;

export function createCompanionTab(kind: CompanionTabKind, id: string, project?: CompanionProject): CompanionTab {
  if (kind === "chat") {
    return { id, kind, title: "侧边聊天" };
  }
  if (kind === "projectFiles" || kind === "projectTerminal") {
    return { id, kind, project, title: kind === "projectFiles" ? "项目目录" : "终端" };
  }
  return {
    id,
    kind,
    title: "新标签页",
    browser: {
      input: "",
      currentUrl: "",
      history: [],
      historyIndex: -1,
      reloadKey: 0,
      error: null,
    },
  };
}

export function normalizeBrowserAddress(input: string): string | null {
  const value = input.trim();
  if (!value) return null;
  const hasScheme = /^[a-z][a-z\d+.-]*:\/\//i.test(value);
  const localAddress = /^(localhost|127(?:\.\d{1,3}){3}|\[::1\])(?::\d+)?(?:[/#?]|$)/i.test(value);
  const candidate = hasScheme ? value : `${localAddress ? "http" : "https"}://${value}`;
  return replyLinkUrl(candidate);
}

export function browserAddressTitle(address: string): string {
  try {
    const url = new URL(address);
    return url.host || "新标签页";
  } catch {
    return "新标签页";
  }
}

export function updateBrowserInput(
  tab: BrowserCompanionTab,
  input: string,
): BrowserCompanionTab {
  return { ...tab, browser: { ...tab.browser, input, error: null } };
}

export function commitBrowserAddress(
  tab: BrowserCompanionTab,
  input: string,
): BrowserCompanionTab {
  const currentUrl = normalizeBrowserAddress(input);
  if (!currentUrl) {
    return {
      ...tab,
      browser: {
        ...tab.browser,
        input,
        error: "请输入有效的 HTTP 或 HTTPS 地址。",
      },
    };
  }
  const currentHistoryEntry = tab.browser.history[tab.browser.historyIndex];
  const reloadCurrentEntry = currentHistoryEntry === currentUrl;
  const pendingHistory = reloadCurrentEntry
    ? tab.browser.history
    : [...tab.browser.history.slice(0, tab.browser.historyIndex + 1), currentUrl];
  const history = pendingHistory.slice(-browserHistoryLimit);
  return {
    ...tab,
    title: browserAddressTitle(currentUrl),
    browser: {
      ...tab.browser,
      input: currentUrl,
      currentUrl,
      history,
      historyIndex: reloadCurrentEntry ? tab.browser.historyIndex : history.length - 1,
      reloadKey: tab.browser.reloadKey + 1,
      actualUrl: reloadCurrentEntry ? tab.browser.actualUrl : undefined,
      error: null,
    },
  };
}

export function moveBrowserHistory(
  tab: BrowserCompanionTab,
  direction: -1 | 1,
): BrowserCompanionTab {
  const historyIndex = tab.browser.historyIndex + direction;
  const currentUrl = tab.browser.history[historyIndex];
  if (!currentUrl) return tab;
  return {
    ...tab,
    title: browserAddressTitle(currentUrl),
    browser: {
      ...tab.browser,
      input: currentUrl,
      currentUrl,
      historyIndex,
      actualUrl: undefined,
      reloadKey: tab.browser.reloadKey + 1,
      error: null,
    },
  };
}

export function reloadBrowserTab(tab: BrowserCompanionTab): BrowserCompanionTab {
  if (!tab.browser.currentUrl) return tab;
  return {
    ...tab,
    browser: {
      ...tab.browser,
      reloadKey: tab.browser.reloadKey + 1,
      error: null,
    },
  };
}

export function acceptBrowserLocation(tab: BrowserCompanionTab, location: SideBrowserLocation): BrowserCompanionTab {
  const { currentUrl, actualUrl, input, reloadKey } = tab.browser;
  if (tab.id !== location.tabId || currentUrl !== location.requestedUrl || reloadKey !== location.revision) return tab;
  const url = replyLinkUrl(location.url);
  if (!url || url === actualUrl) return tab;
  return {
    ...tab,
    title: browserAddressTitle(url),
    browser: { ...tab.browser, actualUrl: url, input: input === (actualUrl ?? currentUrl) ? url : input },
  };
}
