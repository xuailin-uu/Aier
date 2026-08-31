import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

import { describe, expect, it } from "vitest";

import { ElementButton, ElementCard, ElementRadio } from "../components/ui/Element";

const settingsSource = readFileSync(new URL("./SettingsPage.tsx", import.meta.url), "utf8");
const providersSource = readFileSync(
  new URL("../features/ai-settings/AiProvidersPage.tsx", import.meta.url),
  "utf8",
);
const modelsSource = readFileSync(
  new URL("../features/ai-settings/AiModelsPage.tsx", import.meta.url),
  "utf8",
);
const elementAdapterSource = readFileSync(
  new URL("../components/ui/Element.ts", import.meta.url),
  "utf8",
);
const appStyles = readFileSync(new URL("../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../styles/tokens.css", import.meta.url), "utf8");
const agentRules = readFileSync(new URL("../../AGENTS.md", import.meta.url), "utf8");

describe("设置页 Element 组件与视觉规范", () => {
  it("选用的 Element 基础组件可由当前 React 渲染", () => {
    expect(renderToStaticMarkup(createElement(ElementButton, null, "保存"))).toContain("保存");
    expect(renderToStaticMarkup(createElement(ElementCard, null, "外观"))).toContain("外观");
    expect(
      renderToStaticMarkup(createElement(ElementRadio, { value: "dark" }, "深色")),
    ).toContain('type="radio"');
  });

  it("直接复用 Element 基础组件并保留严格类型适配", () => {
    expect(settingsSource).toContain("ElementButton as Button");
    expect(settingsSource).toContain("ElementCard as Card");
    expect(settingsSource).toContain("ElementRadio as Radio");
    expect(providersSource).toContain("ElementButton as Button");
    expect(modelsSource).toContain("ElementButton as Button");
    expect(elementAdapterSource).toContain("src/button/Button.js");
    expect(elementAdapterSource).toContain("src/card/Card.js");
    expect(elementAdapterSource).toContain("src/radio/Radio.js");
    expect(elementAdapterSource).toContain(
      "ElementReactButton as unknown as ComponentType<ElementButtonProps>",
    );
    expect(elementAdapterSource).not.toMatch(/ElementReact(?:Alert|Input|Tag)/);
    expect(elementAdapterSource).not.toContain("function ElementButton");
  });

  it("设置功能区与外部侧栏等宽并使用无折叠的扁平分组", () => {
    expect(appStyles).toMatch(
      /\.settings-layout\s*\{[^}]*grid-template-columns:\s*var\(--sidebar-width\) minmax\(0, 1fr\);/s,
    );
    expect(settingsSource).toContain("settingsNavigationGroups.map");
    expect(settingsSource).not.toContain("settings-navigation__group-title");
    expect(settingsSource).not.toContain("settings-navigation__children");
  });

  it("菜单悬停与主操作使用设置页中性色令牌", () => {
    expect(tokens).toMatch(/--settings-navigation-hover:\s*#eceaed;/);
    expect(tokens).toMatch(
      /\[data-theme="dark"\][\s\S]*--settings-navigation-hover:\s*var\(--muted\);/,
    );
    expect(appStyles).toMatch(
      /\.settings-page \.settings-navigation__item\.el-button:hover,[\s\S]*background:\s*var\(--settings-navigation-hover\);/,
    );
    expect(appStyles).toMatch(
      /settings-action--primary\.el-button[\s\S]*background:\s*var\(--settings-primary\);/,
    );
    expect(providersSource).not.toContain("button button--primary");
    expect(modelsSource).not.toContain("button button--primary");
  });

  it("删除操作统一消费浅红背景和红色前景令牌", () => {
    expect(appStyles).toMatch(
      /settings-action--delete\.el-button[\s\S]*color:\s*var\(--delete-action-foreground\);[\s\S]*background:\s*var\(--delete-action-background\);/,
    );
    expect(providersSource).toContain("settings-action--delete");
    expect(modelsSource).toContain("settings-action--delete");
  });

  it("AGENTS 规则固定 Element 优先级、主题和宽度约束", () => {
    expect(agentRules).toContain("设置页面的基础控件优先使用 [Element React]");
    expect(agentRules).toContain("设置页面不得直接沿用 Element 默认蓝色主题");
    expect(agentRules).toContain("设置页左侧功能区固定使用 `--sidebar-width`");
    expect(agentRules).toContain("`#eceaed`");
    expect(agentRules).toContain("禁止在 Windows CMD 与 WSL 之间复用或交替修改 `node_modules/`");
  });
});
