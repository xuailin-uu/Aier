/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const panelSource = readFileSync(new URL("./AiChatCompanionPanel.tsx", import.meta.url), "utf8");
const transientChatSource = readFileSync(
  new URL("./AiTransientSideChat.tsx", import.meta.url),
  "utf8",
);
const transientBackendSource = readFileSync(
  new URL("../../../src-tauri/src/modules/ai/transient_chat.rs", import.meta.url),
  "utf8",
);
const mainCapabilitySource = readFileSync(
  new URL("../../../src-tauri/capabilities/main-window.json", import.meta.url),
  "utf8",
);
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("文本对话辅助面板布局", () => {
  it("主对话区与侧边聊天区都保留折叠参数工具栏的单行下限", () => {
    expect(pageSource).toContain('<ResizablePanel defaultSize="62%" minSize="28.25rem">');
    expect(pageSource).toContain('<ResizablePanel defaultSize="38%" minSize="28.25rem">');
  });

  it("限制模型选择器宽度并截断过长模型名称", () => {
    expect(pageSource).toContain('className="ai-chat-model__name"');
    expect(transientChatSource).toContain('className="ai-chat-model__name"');
    expect(appCss).toMatch(/\.ai-chat-model \{[^}]*max-width:12rem;/s);
    expect(appCss).toMatch(
      /\.ai-chat-model__name \{[^}]*text-overflow:ellipsis;[^}]*white-space:nowrap;/s,
    );
  });

  it("让浏览器标签内容和原生 WebView 容器填满剩余区域", () => {
    expect(appCss).toMatch(
      /\.ai-chat-companion__tab-content\s*\{[^}]*position: absolute;[^}]*inset: 0;/s,
    );
    expect(panelSource).toContain("new Webview(getCurrentWindow(), webviewLabel");
    expect(panelSource).toContain("new ResizeObserver(scheduleBoundsSync)");
    expect(panelSource).not.toContain("<iframe");
  });

  it("关闭、切换和重载浏览器标签时有界管理原生 WebView 生命周期", () => {
    expect(panelSource).toContain("const lifecycleQueueRef = useRef<Promise<void>>");
    expect(panelSource).toContain("if (webview) await webview.close()");
    expect(panelSource).toContain("await request.webview.hide()");
    expect(panelSource).toContain("await request.webview.show()");
    expect(panelSource).toContain("const browserWebviewCreationTimeoutMs = 10_000;");
  });

  it("只给可信主 WebView 浏览器生命周期权限", () => {
    expect(mainCapabilitySource).toContain('"webviews": ["main"]');
    expect(mainCapabilitySource).not.toContain('"windows": ["main"]');
    expect(mainCapabilitySource).toContain('"core:webview:allow-create-webview"');
    expect(mainCapabilitySource).toContain('"core:webview:allow-webview-close"');
  });

  it("让新增按钮紧跟标签列表并由标签栏限制溢出", () => {
    const listEnd = panelSource.indexOf("</Tabs.List>");
    const addMenu = panelSource.indexOf("<DropdownMenu>", listEnd);
    expect(listEnd).toBeGreaterThan(0);
    expect(addMenu).toBeGreaterThan(listEnd);
    expect(appCss).toMatch(
      /\.ai-chat-companion__tab-list\s*\{[^}]*flex: 0 1 auto;[^}]*overflow-x: auto;[^}]*overflow-y: hidden;/s,
    );
  });

  it("侧边聊天使用独立内存输入面板并继续用 XMarkdown 渲染", () => {
    expect(pageSource.match(/className="ai-chat-composer"/g)).toHaveLength(1);
    expect(pageSource).toContain('{renderComposer("primary")}');
    expect(panelSource).toContain("<AiTransientSideChat");
    expect(transientChatSource).toContain('className="ai-chat-composer"');
    expect(transientChatSource).toContain("<MessageResponse");
    expect(transientChatSource).toContain("commands.startAiTransientChat");
    expect(transientChatSource).not.toContain("createAiChatConversation");
    expect(transientChatSource).not.toContain("ai-chat-side-chat__header");
  });

  it("临时侧聊默认空白且后端不依赖持久化存储", () => {
    expect(transientChatSource).toContain("useState<TransientMessage[]>([])");
    expect(transientChatSource).not.toMatch(/localStorage|sessionStorage|zustand/);
    expect(transientBackendSource).toContain("TaskRegistry");
    expect(transientBackendSource).not.toMatch(/sqlx|Persistence/);
  });
});
