/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const panelSource = readFileSync(new URL("./AiChatCompanionPanel.tsx", import.meta.url), "utf8");
const webPreviewSource = readFileSync(
  new URL("../../components/ai-elements/web-preview.tsx", import.meta.url),
  "utf8",
);
const transientChatSource = readFileSync(
  new URL("./AiTransientSideChat.tsx", import.meta.url),
  "utf8",
);
const transientBackendSource = readFileSync(
  new URL("../../../src-tauri/src/modules/ai/transient_chat.rs", import.meta.url),
  "utf8",
);
const mainChatBackendSource = readFileSync(
  new URL("../../../src-tauri/src/modules/ai/chat.rs", import.meta.url),
  "utf8",
);
const aiServiceSource = readFileSync(
  new URL("../../../src-tauri/src/modules/ai/service.rs", import.meta.url),
  "utf8",
);
const mainCapabilitySource = readFileSync(
  new URL("../../../src-tauri/capabilities/main-window.json", import.meta.url),
  "utf8",
);
const desktopManifestSource = readFileSync(
  new URL("../../../src-tauri/Cargo.toml", import.meta.url),
  "utf8",
);
const buildSource = readFileSync(new URL("../../../src-tauri/build.rs", import.meta.url), "utf8");
const defaultPermissionSource = readFileSync(
  new URL("../../../src-tauri/permissions/default.toml", import.meta.url),
  "utf8",
);
const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("文本对话辅助面板布局", () => {
  it("主对话区与侧边聊天区都保留折叠参数工具栏的单行下限", () => {
    expect(pageSource).toContain('const chatPaneMinSize = "28.25rem"');
    expect(pageSource).toContain('<ResizablePanel defaultSize="62%" minSize={companionSplit ? chatPaneMinSize : 0}');
    expect(pageSource).toContain('<ResizablePanel defaultSize="38%" minSize={companionSplit ? chatPaneMinSize : 0}');
  });

  it("双栏最小宽度仅由聊天区域承担，切换全屏保持会话列表的宽度约束", () => {
    const workspace = pageSource.slice(pageSource.indexOf("function AiChatWorkspace"), pageSource.indexOf("export function AiChatPage"));
    expect(workspace).toContain('<ResizablePanel minSize={chatPaneMinSize}>');
    expect(workspace).not.toMatch(/companionView|companionSplit|hasCompanion/);
    expect(pageSource).toContain('minWidth: companionSplit ? `calc(${chatPaneMinSize} * 2 + 1px)`');
    expect(appCss).toMatch(/\.ai-chat-main \{[^}]*overflow-x:auto/);
  });

  it("限制模型选择器宽度并截断过长模型名称", () => {
    expect(pageSource).toContain('className="ai-chat-model__name"');
    expect(transientChatSource).toContain('className="ai-chat-model__name"');
    expect(appCss).toMatch(/\.ai-chat-model \{[^}]*max-width:12rem;/s);
    expect(appCss).toMatch(
      /\.ai-chat-model__name \{[^}]*text-overflow:ellipsis;[^}]*white-space:nowrap;/s,
    );
  });

  it("使用 AI SDK Elements WebPreview 在标签容器内嵌网页", () => {
    expect(appCss).toMatch(
      /\.ai-chat-companion__tab-content\s*\{[^}]*position: absolute;[^}]*inset: 0;/s,
    );
    expect(panelSource).toContain("<WebPreview");
    expect(panelSource).toContain("<WebPreviewNavigation");
    expect(panelSource).toContain("<WebPreviewBody");
    expect(webPreviewSource).toContain("<iframe");
    expect(webPreviewSource).toContain("allow-scripts allow-same-origin allow-forms");
  });

  it("网页 iframe 随容器和分割面板自适应宽高", () => {
    expect(appCss).toMatch(/\.ai-chat-browser\s*\{[^}]*height: 100%;[^}]*flex-direction: column;/s);
    expect(appCss).toMatch(/\.ai-element-web-preview__body\s*\{[^}]*min-height: 0;[^}]*flex: 1 1 0;/s);
    expect(appCss).toMatch(/\.ai-element-web-preview__frame\s*\{[^}]*width: 100%;[^}]*height: 100%;/s);
    expect(panelSource).toContain("tab.browser.reloadKey");
  });

  it("不再创建原生子 WebView 或保留其权限", () => {
    expect(panelSource).not.toMatch(/@tauri-apps\/api\/(webview|window|dpi)/);
    expect(panelSource).not.toContain("new Webview");
    expect(mainCapabilitySource).toContain('"webviews": ["main"]');
    expect(mainCapabilitySource).not.toContain('"windows": ["main"]');
    expect(mainCapabilitySource).not.toContain('"core:webview:');
    expect(desktopManifestSource).not.toContain('"tauri/unstable"');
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

  it("侧边聊天复用主聊天生成核心、IPC 权限与脱敏调试日志", () => {
    expect(transientBackendSource).toContain("stream_chat_history(");
    expect(mainChatBackendSource).toContain("stream_chat_history(");
    expect(mainChatBackendSource).toContain("pub(super) async fn stream_chat_history");
    expect(aiServiceSource).toContain('target: "ai::request"');
    expect(aiServiceSource).toContain('target: "ai::http"');
    expect(transientBackendSource).toContain('target: "ai::task"');
    expect(transientBackendSource).toContain('"transient AI chat generation failed"');
    expect(buildSource).toContain('"start_ai_transient_chat"');
    expect(buildSource).toContain('"cancel_ai_transient_chat"');
    expect(defaultPermissionSource).toContain('"allow-start-ai-transient-chat"');
    expect(defaultPermissionSource).toContain('"allow-cancel-ai-transient-chat"');
  });
});
