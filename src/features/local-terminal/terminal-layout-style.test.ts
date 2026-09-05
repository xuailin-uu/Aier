/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const terminalPaneSource = readFileSync(new URL("./TerminalPane.tsx", import.meta.url), "utf8");

function cssRule(selector: string) {
  const start = appStyles.indexOf(`${selector} {`);
  const end = appStyles.indexOf("}", start);
  return start >= 0 && end >= 0 ? appStyles.slice(start, end + 1) : "";
}

describe("本地终端分割线与滚动条样式", () => {
  it("将分割线显示为 1px，同时保留更宽的拖拽命中区", () => {
    expect(cssRule(".terminal-workspace__body > .panel-resizer")).toContain("width: 1px;");
    expect(cssRule(".terminal-workspace__body > .panel-resizer::before")).toContain(
      "width: var(--space-2);",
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
});
