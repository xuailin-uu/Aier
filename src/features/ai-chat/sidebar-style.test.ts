/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appCss = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const sidebarSource = readFileSync(new URL("./AiChatSidebar.tsx", import.meta.url), "utf8");

describe("AI 会话侧栏操作样式", () => {
  it("为浅色模式会话列表使用指定的面板背景", () => {
    expect(tokensCss).toContain("--conversation-list-background: var(--split-pane-sidebar-background);");
    expect(appCss).toContain("background:var(--conversation-list-background);");
  });

  it("为浅色模式历史会话选中项使用指定背景", () => {
    expect(tokensCss).toContain("--conversation-list-selected: var(--split-pane-item-selected);");
    expect(appCss).toContain("background:var(--conversation-list-selected);");
  });

  it("为浅色模式会话项移入状态使用指定背景", () => {
    expect(tokensCss).toContain("--conversation-list-item-hover: var(--split-pane-item-hover);");
    expect(appCss).toContain(
      ".ai-chat-conversation-row:hover,.ai-chat-conversation-row:focus-within { background:var(--conversation-list-item-hover); }",
    );
  });

  it("为折叠态顶部按钮和展开态折叠按钮应用指定的浅色移入背景", () => {
    expect(tokensCss).toContain("--conversation-list-panel-action-hover: var(--split-pane-button-hover);");
    expect(appCss).toContain(
      ".ai-chat-sidebar__collapsed-actions > .icon-button:hover:not(:disabled) { background:var(--conversation-list-panel-action-hover); }",
    );
    expect(appCss).toContain(
      ".ai-chat-sidebar__header > .icon-button:hover:not(:disabled) { background:var(--conversation-list-panel-action-hover); }",
    );
  });

  it("折叠后保持展开、新建、搜索的操作顺序", () => {
    const collapsedStart = sidebarSource.indexOf('if (collapsed) {');
    const collapsedEnd = sidebarSource.indexOf('<nav className="ai-chat-sidebar__collapsed-groups"');
    const collapsedActions = sidebarSource.slice(collapsedStart, collapsedEnd);
    const expandIndex = collapsedActions.indexOf("<PanelLeftOpen");
    const createIndex = collapsedActions.indexOf("<MessageSquarePlus");
    const searchIndex = collapsedActions.indexOf("<Search");

    expect(expandIndex).toBeGreaterThanOrEqual(0);
    expect(createIndex).toBeGreaterThanOrEqual(0);
    expect(searchIndex).toBeGreaterThanOrEqual(0);
    expect(expandIndex).toBeLessThan(createIndex);
    expect(createIndex).toBeLessThan(searchIndex);
  });

  it("点击搜索会话后在原位置切换为搜索输入框", () => {
    const controlsStart = sidebarSource.indexOf('<div className="ai-chat-sidebar__controls">');
    const controlsEnd = sidebarSource.indexOf("<GeneratedImageSidebarSection", controlsStart);
    const controlsSource = sidebarSource.slice(controlsStart, controlsEnd);

    expect(controlsSource).toContain('className={`ai-chat-sidebar__search-row${searchOpen ? " is-open" : ""}`}');
    expect(controlsSource).toContain('aria-hidden={searchOpen}');
    expect(controlsSource).toContain('tabIndex={searchOpen ? -1 : undefined}');
    expect(controlsSource).toContain('className="search-field ai-chat-search"');
    expect(controlsSource).toContain('aria-label="关闭会话搜索"');
    expect(controlsSource).toContain('className="ai-chat-sidebar-action ai-chat-sidebar__search-trigger"');
    expect(appCss).toContain(".ai-chat-sidebar__search-row { display:grid; width:100%; min-width:0; height:var(--control-height); }");
  });

  it("用可降级的淡入淡出衔接搜索按钮和输入框", () => {
    expect(appCss).toContain(
      "transition:opacity var(--duration-normal) var(--ease-standard),visibility 0s linear var(--duration-normal);",
    );
    expect(appCss).toContain(
      ".ai-chat-sidebar__search-row.is-open .ai-chat-sidebar__search-trigger { opacity:0; visibility:hidden; pointer-events:none;",
    );
    expect(appCss).toContain(
      ".ai-chat-sidebar__search-row.is-open .ai-chat-search { opacity:1; visibility:visible; pointer-events:auto;",
    );
    expect(appCss).toMatch(
      /@media \(prefers-reduced-motion: reduce\)\s*\{[\s\S]*transition-duration: 0\.01ms !important;/,
    );
  });

  it("项目与会话操作在悬停、键盘聚焦或菜单打开时显示", () => {
    expect(tokensCss).toContain("--conversation-list-more-foreground: var(--sidebar-muted);");
    expect(tokensCss).toContain("--conversation-list-more-hover-foreground: #000000;");
    expect(appCss).toMatch(
      /\.ai-chat-row-action \{[^}]*color:var\(--conversation-list-more-foreground\);[^}]*background:transparent;[^}]*opacity:0;[^}]*pointer-events:none;/,
    );
    expect(appCss).toMatch(
      /:is\(\.ai-chat-group-row,\.ai-chat-conversation-row\):is\(:hover,:has\(:focus-visible\),:has\(> \.ai-chat-row-action\[data-state="open"\]\)\) > \.ai-chat-row-action \{[^}]*opacity:1;[^}]*pointer-events:auto;/,
    );
    expect(appCss).toMatch(
      /\.ai-chat-row-action:is\(:hover,:active,\[data-state="open"\]\):enabled \{[^}]*color:var\(--conversation-list-more-hover-foreground\);[^}]*background:transparent;/,
    );
  });

  it("创建分组按钮移入时保持透明背景", () => {
    expect(appCss).toContain(".ai-chat-section-row > .icon-button:hover { background:transparent; }");
  });

  it("深色模式使用共享布局的独立悬停和选中表面", () => {
    expect(tokensCss).toContain("--split-pane-item-hover: #2c2c2c;");
    expect(tokensCss).toContain("--split-pane-item-selected: #383838;");
    expect(tokensCss).toContain("--split-pane-button-hover: #33363e;");
    expect(tokensCss).toContain("--conversation-list-item-hover: var(--split-pane-item-hover);");
    expect(tokensCss).toContain("--conversation-list-panel-action-hover: var(--split-pane-button-hover);");
    expect(tokensCss).toContain("--conversation-list-more-hover-foreground: var(--foreground);");
  });

  it("会话状态位支持询问用户问题徽章、运行转圈和失败图标", () => {
    expect(sidebarSource).toContain("awaitingInputConversationIds?: ReadonlySet<string>;");
    expect(sidebarSource).toContain("failedConversationIds?: ReadonlySet<string>;");
    expect(sidebarSource).toContain('className="badge badge--warning ai-chat-conversation-row__badge"');
    expect(sidebarSource).toContain("询问用户问题");
    expect(sidebarSource).toContain('className="ai-chat-conversation-row__failed"');
    expect(sidebarSource).toContain("<CircleX");
    expect(sidebarSource).toContain('<LoaderCircle className="is-spinning" size={13} aria-label="会话正在生成" />');
    expect(sidebarSource.indexOf("awaitingInput ?")).toBeGreaterThanOrEqual(0);
    expect(sidebarSource.indexOf("awaitingInput ?")).toBeLessThan(sidebarSource.indexOf("active ?"));
    expect(sidebarSource.indexOf("active ?")).toBeLessThan(sidebarSource.indexOf("failed ?"));
    expect(appCss).toContain(
      ".ai-chat-conversation-row__failed { display:grid; place-items:center; margin-inline:var(--space-1); color:var(--destructive); }",
    );
    expect(appCss).toContain(
      ".ai-chat-conversation-row__badge { flex:0 0 auto; margin-inline:var(--space-1); padding-inline:var(--space-2); line-height:1; white-space:nowrap; }",
    );
  });
});
