import { afterEach, describe, expect, it, vi } from "vitest";
import { commands, type SideBrowserAction } from "../../lib/ipc/bindings";
import { registerSideBrowserTab, updateSideBrowser } from "./side-browser-updates";

const firstTab = "browser-first";
const secondTab = "browser-second";
const firstUrl = "https://example.com/";
const followedUrl = "https://example.com/article";
const show = (url = firstUrl, revision = 0): SideBrowserAction => ({
  kind: "show", url, resumeUrl: null, revision, x: 20, y: 20, width: 300, height: 200,
});
const empty = { status: "ok", data: null } as const;

afterEach(() => vi.restoreAllMocks());

describe("侧边浏览器实例切换", () => {
  it("创建尚未结束时只保留最新请求，收起后不再创建被跳过的标签", async () => {
    let resolveFirst!: (result: typeof empty) => void;
    const first = new Promise<typeof empty>((resolve) => { resolveFirst = resolve; });
    const invoke = vi.spyOn(commands, "updateAiSideBrowser")
      .mockReturnValueOnce(first)
      .mockResolvedValue(empty);

    updateSideBrowser({ tabId: firstTab, action: show() });
    updateSideBrowser({ tabId: firstTab, action: { kind: "close" } });
    updateSideBrowser({ tabId: secondTab, action: show("https://other.example/") });
    updateSideBrowser({ tabId: secondTab, action: { kind: "close" } });

    expect(invoke.mock.calls).toEqual([[firstTab, show()]]);
    resolveFirst(empty);
    await vi.waitFor(() => expect(invoke.mock.calls).toEqual([
      [firstTab, show()],
      [firstTab, { kind: "close" }],
    ]));
  });

  it("旧标签延迟关闭不能挤掉下一标签的显示请求", async () => {
    const invoke = vi.spyOn(commands, "updateAiSideBrowser").mockResolvedValue(empty);
    updateSideBrowser({ tabId: firstTab, action: show() });
    updateSideBrowser({ tabId: secondTab, action: show() });
    updateSideBrowser({ tabId: firstTab, action: { kind: "close" } });
    await vi.waitFor(() => expect(invoke).toHaveBeenLastCalledWith(secondTab, show()));
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("切回仍打开的标签时，在下一次创建前恢复页内导航后的地址", async () => {
    const unregister = registerSideBrowserTab(firstTab);
    const invoke = vi.spyOn(commands, "updateAiSideBrowser").mockResolvedValue(empty)
      .mockResolvedValueOnce({
        status: "ok",
        data: { tabId: firstTab, requestedUrl: firstUrl, revision: 0, url: followedUrl },
      });

    try {
      updateSideBrowser({ tabId: secondTab, action: show("https://other.example/") });
      updateSideBrowser({ tabId: firstTab, action: show() });

      await vi.waitFor(() => expect(invoke).toHaveBeenLastCalledWith(firstTab, {
        ...show(), resumeUrl: followedUrl,
      }));
    } finally {
      unregister();
    }
  });

  it("标签关闭或显式刷新后不使用之前记录的地址", async () => {
    const unregister = registerSideBrowserTab(firstTab);
    const invoke = vi.spyOn(commands, "updateAiSideBrowser").mockResolvedValue(empty);
    const snapshot = {
      status: "ok",
      data: { tabId: firstTab, requestedUrl: firstUrl, revision: 0, url: followedUrl },
    } as const;

    try {
      invoke.mockResolvedValueOnce(snapshot);
      updateSideBrowser({ tabId: firstTab, action: { kind: "close" } });
      updateSideBrowser({ tabId: firstTab, action: show(firstUrl, 1) });
      await vi.waitFor(() => expect(invoke).toHaveBeenLastCalledWith(firstTab, show(firstUrl, 1)));

      invoke.mockResolvedValueOnce(snapshot);
      updateSideBrowser({ tabId: firstTab, action: { kind: "close" } });
      unregister();
      updateSideBrowser({ tabId: firstTab, action: show() });
      await vi.waitFor(() => expect(invoke.mock.calls).toHaveLength(4));
      expect(invoke).toHaveBeenLastCalledWith(firstTab, show());
    } finally {
      unregister();
    }
  });
});
