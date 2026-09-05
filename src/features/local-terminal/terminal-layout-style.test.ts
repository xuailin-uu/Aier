/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const terminalPaneSource = readFileSync(new URL("./TerminalPane.tsx", import.meta.url), "utf8");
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
    expect(terminalPaneSource).toContain("const TERMINAL_SCROLLBAR_WIDTH = 6;");
    expect(terminalPaneSource).toContain(
      "overviewRuler: { width: TERMINAL_SCROLLBAR_WIDTH },",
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

    const initialFrame = terminalPaneSource.indexOf("const initialFitFrame");
    const initialFit = terminalPaneSource.indexOf("fit.fit();", initialFrame);
    const sessionStart = terminalPaneSource.indexOf("startPromise =", initialFit);
    expect(initialFrame).toBeGreaterThan(-1);
    expect(initialFit).toBeGreaterThan(initialFrame);
    expect(sessionStart).toBeGreaterThan(initialFit);
  });

  it("不在活动终端窗格边缘绘制额外直线", () => {
    expect(cssRule(".terminal-pane")).not.toContain("outline:");
    expect(cssRule(".terminal-pane.is-active")).toBe("");
  });

  it("不把 xterm 概览标尺边框留成默认白色", () => {
    expect(commandBlockSource).toContain('const background = token("--terminal-background");');
    expect(commandBlockSource).toContain("overviewRulerBorder: background,");
  });

  it("拖拽分割线期间推迟终端重排，结束后只重排一次", () => {
    expect(terminalPaneSource).toContain("if (isLayoutDragActive()) {");
    expect(terminalPaneSource).toContain("resizeDeferredByDrag = true;");
    expect(terminalPaneSource).toContain("if (resizeDeferredByDrag) scheduleResize(0);");
    expect(terminalPaneSource).toContain("releaseDragEndListener();");
    expect(localTerminalPageSource).toContain("const releaseDrag = beginLayoutDrag();");
    expect(localTerminalPageSource).toContain("releaseDrag();");
  });
});
