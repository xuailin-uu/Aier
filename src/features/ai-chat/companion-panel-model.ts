export type CompanionTabKind = "browser" | "chat";

export type BrowserTabState = {
  input: string;
  currentUrl: string;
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

export type CompanionTab = BrowserCompanionTab | ChatCompanionTab;

export const maxCompanionTabs = 8;
export const browserHistoryLimit = 50;

export function createCompanionTab(kind: CompanionTabKind, id: string): CompanionTab {
  if (kind === "chat") {
    return { id, kind, title: "侧边聊天" };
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
  try {
    const url = new URL(candidate);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return url.toString();
  } catch {
    return null;
  }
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
      reloadKey: reloadCurrentEntry
        ? tab.browser.reloadKey + 1
        : tab.browser.reloadKey,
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
