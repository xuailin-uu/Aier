/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const terminalPaneSource = readFileSync(new URL("./TerminalPane.tsx", import.meta.url), "utf8");
const terminalRuntimeSource = readFileSync(
  new URL("./terminal-runtime.ts", import.meta.url),
  "utf8",
);
const terminalResizeSource = readFileSync(
  new URL("./terminal-resize-debouncer.ts", import.meta.url),
  "utf8",
);
const commandBlockSource = readFileSync(new URL("./CommandBlockList.tsx", import.meta.url), "utf8");
const localTerminalPageSource = readFileSync(
  new URL("./LocalTerminalPage.tsx", import.meta.url),
  "utf8",
);

function cssRule(selector: string) {
  const marker = `${selector} {`;
  const lineStart = appStyles.indexOf(`\n${marker}`);
  const start = lineStart >= 0 ? lineStart + 1 : appStyles.indexOf(marker);
  const end = appStyles.indexOf("}", start);
  return start >= 0 && end >= 0 ? appStyles.slice(start, end + 1) : "";
}

describe("本地终端分割线与滚动条样式", () => {
  it("隐藏分割器的空闲直线，同时保留拖拽命中区和交互反馈", () => {
    expect(cssRule(".workspace-split-resizer")).toContain("background: transparent;");
    expect(cssRule(".panel-resizer")).toContain("background: transparent;");
    expect(cssRule(".terminal-workspace__body > .panel-resizer")).toContain("width: 1px;");
    expect(cssRule(".terminal-workspace__body > .panel-resizer::before")).toContain(
      "width: var(--space-2);",
    );
    expect(
      cssRule(
        ".workspace-split-resizer:hover,\n.workspace-split-resizer:active,\n.workspace-split-resizer:focus-visible",
      ),
    ).toContain("background: var(--primary);");
    expect(cssRule(".panel-resizer:hover,\n.panel-resizer:active")).toContain(
      "background: var(--primary);",
    );
  });

  it("让 6px 终端滚动条与右侧分割线保持 2px 距离并弱化默认颜色", () => {
    expect(cssRule(".terminal-pane__xterm")).toContain(
      "padding: var(--space-2) 0 var(--space-2) var(--space-2);",
    );
    expect(terminalRuntimeSource).toContain("export const TERMINAL_SCROLLBAR_WIDTH = 6;");
    expect(terminalRuntimeSource).toContain(
      "this.scrollbarWidth = options.scrollbarWidth ?? TERMINAL_SCROLLBAR_WIDTH;",
    );
    expect(terminalRuntimeSource).toContain(
      "scrollbar: { width: this.scrollbarWidth },",
    );
    expect(
      cssRule(
        ".terminal-pane__xterm .xterm .xterm-scrollable-element > .scrollbar.vertical",
      ),
    ).toMatch(/right: 2px !important;[\s\S]*width: 6px !important;/);
    expect(
      cssRule(
        ".terminal-pane__xterm .xterm .xterm-scrollable-element > .scrollbar.vertical > .slider",
      ),
    ).toMatch(/left: 0 !important;[\s\S]*width: 6px !important;[\s\S]*opacity: 0\.65;/);
  });

  it("让历史命令按钮稳定覆盖 xterm 的滚动条层级", () => {
    expect(cssRule(".terminal-pane__history-float")).toContain("z-index: 12;");
    expect(cssRule(".terminal-pane__history-float > .icon-button")).toContain(
      "background: var(--card);",
    );
  });

  it("等待终端字体与首帧布局就绪后再启动会话", () => {
    expect(terminalPaneSource).toContain("void ensureTerminalFontLoaded().then");
    expect(terminalPaneSource).toContain("if (!fontReady) return;");

    const initialDimensions = terminalPaneSource.indexOf(
      "await runtime.waitForInitialDimensions();",
    );
    const releaseBarrier = terminalPaneSource.indexOf(
      "await waitForPaneRelease(pane.id);",
      initialDimensions,
    );
    const sessionStart = terminalPaneSource.indexOf("await start();", releaseBarrier);
    expect(initialDimensions).toBeGreaterThan(-1);
    expect(releaseBarrier).toBeGreaterThan(initialDimensions);
    expect(sessionStart).toBeGreaterThan(releaseBarrier);
  });

  it("不在活动终端窗格边缘绘制额外直线", () => {
    expect(cssRule(".terminal-pane")).not.toContain("outline:");
    expect(cssRule(".terminal-pane.is-active")).toBe("");
  });

  it("不把 xterm 概览标尺边框留成默认白色", () => {
    expect(commandBlockSource).toContain('const background = token("--terminal-background");');
    expect(commandBlockSource).toContain("overviewRulerBorder: background,");
  });

  it("浅色主题下以更高优先级覆盖 xterm 延迟加载样式的黑色视口背景", () => {
    expect(
      cssRule(
        ".terminal-pane__xterm .xterm:not(.allow-transparency) .xterm-viewport",
      ),
    ).toContain("background-color: var(--terminal-background);");
  });

  it("长缓冲立即调整行数并把水平重排延迟 100ms", () => {
    expect(terminalResizeSource).toContain("START_DEBOUNCING_THRESHOLD = 200");
    expect(terminalResizeSource).toContain("DEBOUNCE_RESIZE_X_DELAY = 100");
    expect(terminalResizeSource).toContain("this.callbacks.resizeRows(rows);");
    expect(terminalResizeSource).toContain(
      "this.callbacks.resizeColumns(this.latestColumns);",
    );
    expect(localTerminalPageSource).toContain("const releaseDrag = beginLayoutDrag();");
    expect(localTerminalPageSource).toContain("releaseDrag();");
  });

  it("普通缓冲与全屏备用缓冲的滚轮都完全交给 xterm", () => {
    expect(terminalRuntimeSource).not.toContain("attachCustomWheelEventHandler");
    expect(terminalRuntimeSource).not.toContain("handleWheel(");
    expect(terminalRuntimeSource).toContain("fastScrollSensitivity: 5,");
    expect(terminalRuntimeSource).toContain("scrollSensitivity: 1,");
  });

  it("非活动 Tab 从布局和像素绘制中移除", () => {
    expect(cssRule(".terminal-tab-view.is-hidden,\n.terminal-pane.is-hidden")).toContain(
      "display: none;",
    );
    expect(localTerminalPageSource).toContain(
      'const TerminalTabView = memo(function TerminalTabView',
    );
  });

  it("移除新建标签按钮，并在标签较多时提供完整标签下拉列表", () => {
    expect(localTerminalPageSource).not.toContain("terminal-tabs__new");
    expect(localTerminalPageSource).not.toContain("NewSessionDialog");
    expect(localTerminalPageSource).toContain("const TERMINAL_TAB_OVERFLOW_THRESHOLD = 5;");
    expect(localTerminalPageSource).toContain(
      "workspace.tabs.length > TERMINAL_TAB_OVERFLOW_THRESHOLD",
    );
    expect(localTerminalPageSource).toContain('aria-label="打开终端标签列表"');
    expect(localTerminalPageSource).toMatch(
      /<DropdownMenuContent[\s\S]*workspace\.tabs\.map\(\(tab\) =>/,
    );
    expect(appStyles).not.toContain(".terminal-tabs__new");
    expect(cssRule(".terminal-tabs__overflow")).toContain("width: 2rem;");
  });
});
