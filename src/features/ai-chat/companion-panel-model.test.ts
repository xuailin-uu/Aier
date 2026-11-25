import { describe, expect, it } from "vitest";

import {
  browserHistoryLimit,
  commitBrowserAddress,
  createCompanionTab,
  moveBrowserHistory,
  normalizeBrowserAddress,
  type BrowserCompanionTab,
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
    expect(refreshed.browser.reloadKey).toBe(1);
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
