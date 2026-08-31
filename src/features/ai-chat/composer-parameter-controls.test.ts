/// <reference types="node" />

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const componentSource = readFileSync(
  new URL("./ComposerParameterControls.tsx", import.meta.url),
  "utf8",
);
const pageSource = readFileSync(new URL("./AiChatPage.tsx", import.meta.url), "utf8");
const sideChatSource = readFileSync(
  new URL("./AiTransientSideChat.tsx", import.meta.url),
  "utf8",
);
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");

describe("输入面板参数选择器响应式布局", () => {
  it("主聊天和侧边聊天复用同一个参数选择器组件", () => {
    expect(pageSource).toContain('from "./ComposerParameterControls"');
    expect(sideChatSource).toContain('from "./ComposerParameterControls"');
    expect(pageSource).toContain("<ComposerParameterControls");
    expect(sideChatSource).toContain("<ComposerParameterControls");
    expect(pageSource).not.toContain("function ExtraBodyControlMenu");
    expect(sideChatSource).not.toContain("function ExtraBodyControlMenu");
  });

  it("多个参数在同一弹出面板中复用参数选项内容", () => {
    expect(componentSource).toContain("const canCollapse = controls.length > 1;");
    expect(componentSource).toContain("ai-chat-parameter-controls__menu");
    expect(componentSource.match(/\n\s*<ParameterControlOptions\n/g)).toHaveLength(2);
  });

  it("左右输入面板按自身可用宽度自动合并并在恢复宽度后展开", () => {
    expect(appStyles).toMatch(
      /\.ai-chat-primary-pane \{[^}]*container-type:inline-size;/s,
    );
    expect(appStyles).toMatch(
      /\.ai-chat-side-chat \{[^}]*container-type: inline-size;/s,
    );
    expect(appStyles).toMatch(
      /\.ai-chat-composer \{[^}]*container-type: inline-size;/s,
    );
    expect(appStyles).toMatch(
      /\.ai-chat-parameter-controls__expanded \{\s*display: contents;\s*\}/,
    );
    expect(appStyles).toMatch(
      /\.ai-chat-parameter-controls__compact \{\s*display: none;\s*\}/,
    );
    expect(appStyles).toMatch(
      /@container \(max-width: 32rem\) \{[\s\S]*?\.ai-chat-parameter-controls\[data-can-collapse="true"\] > \.ai-chat-parameter-controls__expanded \{\s*display: none;\s*\}[\s\S]*?\.ai-chat-parameter-controls\[data-can-collapse="true"\] > \.ai-chat-parameter-controls__compact \{\s*display: contents;\s*\}/,
    );
  });
});
