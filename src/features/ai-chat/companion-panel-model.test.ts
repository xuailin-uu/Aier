import { describe, expect, it } from "vitest";

import {
  acceptBrowserLocation,
  addCompanionTab,
  browserHistoryLimit,
  commitBrowserAddress,
  createCompanionTab,
  emptyCompanionTab,
  removeCompanionTab,
  moveBrowserHistory,
  normalizeBrowserAddress,
  type BrowserCompanionTab,
  type CompanionTabs,
} from "./companion-panel-model";

describe("文本对话辅助面板模型", () => {
  it("为本机地址使用 HTTP，并为普通域名补全 HTTPS", () => {
    expect(normalizeBrowserAddress("127.0.0.1:5173")).toBe("http://127.0.0.1:5173/");
    expect(normalizeBrowserAddress("localhost:1420/demo")).toBe("http://localhost:1420/demo");
    expect(normalizeBrowserAddress("example.com/docs")).toBe("https://example.com/docs");
  });

  it("拒绝非 HTTP 协议并保留可访问的错误信息", () => {
    const tab = createCompanionTab("browser", "browser-1") as BrowserCompanionTab;
    const next = commitBrowserAddress(tab, "file:///C:/secret.txt");
    expect(next.browser.currentUrl).toBe("");
    expect(next.browser.error).toBe("请输入有效的 HTTP 或 HTTPS 地址。");
    expect(normalizeBrowserAddress("https://user:pass@example.com")).toBeNull();
    expect(normalizeBrowserAddress("mailto:user@example.com")).toBeNull();
  });

  it("截断前进历史并支持后退和前进", () => {
    let tab = createCompanionTab("browser", "browser-1") as BrowserCompanionTab;
    tab = commitBrowserAddress(tab, "example.com/one");
    tab = commitBrowserAddress(tab, "example.com/two");
    tab = moveBrowserHistory(tab, -1);
    expect(tab.browser.currentUrl).toBe("https://example.com/one");
    tab = commitBrowserAddress(tab, "example.com/three");
    expect(tab.browser.history).toEqual([
      "https://example.com/one",
      "https://example.com/three",
    ]);
    expect(moveBrowserHistory(tab, 1)).toBe(tab);
  });

  it("再次提交当前地址时刷新页面但不追加历史", () => {
    let tab = createCompanionTab("browser", "browser-1") as BrowserCompanionTab;
    tab = commitBrowserAddress(tab, "example.com/one");
    tab = commitBrowserAddress(tab, "example.com/two");
    tab = moveBrowserHistory(tab, -1);
    const refreshed = commitBrowserAddress(tab, tab.browser.input);
    expect(refreshed.browser.history).toEqual([
      "https://example.com/one",
      "https://example.com/two",
    ]);
    expect(refreshed.browser.historyIndex).toBe(0);
    expect(refreshed.browser.reloadKey).toBe(tab.browser.reloadKey + 1);
  });

  it("将每个浏览器标签的历史记录限制在固定上限", () => {
    let tab = createCompanionTab("browser", "browser-1") as BrowserCompanionTab;
    for (let index = 0; index < browserHistoryLimit + 5; index += 1) {
      tab = commitBrowserAddress(tab, `example.com/${index}`);
    }
    expect(tab.browser.history).toHaveLength(browserHistoryLimit);
    expect(tab.browser.history[0]).toBe("https://example.com/5");
  });
});

it("首个内容填充空白标签，后续新内容保留原标签和导航记录", () => {
  const first = addCompanionTab({ tabs: [emptyCompanionTab("first")], activeTabId: "first" },
    id => commitBrowserAddress(createCompanionTab("browser", id) as BrowserCompanionTab, "one.test"),
    () => "unused");
  expect(first.tabs.map(tab => tab.id)).toEqual(["first"]);
  const second = addCompanionTab(first, id => createCompanionTab("browser", id), () => "second");
  expect(second.activeTabId).toBe("second");
  expect(second.tabs[0]).toEqual(first.tabs[0]);
  expect(removeCompanionTab(second, "second", () => "blank")).toEqual(first);
  expect(removeCompanionTab(first, "first", () => "blank").tabs[0]).toEqual(emptyCompanionTab("blank"));
});

it("连续打开大量侧栏标签后可选中末项、填充空白页并关闭，不替换之前的内容", () => {
  let state: CompanionTabs = { tabs: [emptyCompanionTab("0")], activeTabId: "0" };
  for (let index = 0; index < 100; index++) {
    state = addCompanionTab(state, id => createCompanionTab(index % 2 ? "chat" : "browser", id), () => String(index));
  }
  expect(state.tabs.map(tab => tab.id)).toEqual(Array.from({ length: 100 }, (_, index) => String(index)));
  expect(state.activeTabId).toBe("99");
  const blank = addCompanionTab(state, emptyCompanionTab, () => "blank", false);
  const filled = addCompanionTab(blank, id => createCompanionTab("projectFiles", id), () => "unused");
  expect(filled.tabs.at(-1)).toMatchObject({ id: "blank", kind: "projectFiles" });
  expect(removeCompanionTab(filled, "blank", () => "unused")).toEqual(state);
});

it("只接受对应导航版本的站点地址，旧重定向不会覆盖新标签地址", () => {
  const first = commitBrowserAddress(createCompanionTab("browser", "tab") as BrowserCompanionTab, "https://one.test");
  const redirect = { tabId: first.id, requestedUrl: first.browser.currentUrl, revision: first.browser.reloadKey, url: "https://redirect.test/" };
  const landed = acceptBrowserLocation(first, redirect);
  expect(landed.title).toBe("redirect.test");
  expect(landed.browser.actualUrl).toBe(redirect.url);
  const second = commitBrowserAddress(landed, "https://two.test");
  const cancelled = moveBrowserHistory(second, -1);
  expect(acceptBrowserLocation(second, redirect)).toBe(second);
  expect(acceptBrowserLocation(cancelled, redirect)).toBe(cancelled);
});
