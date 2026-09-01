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
const remoteModelsSource = readFileSync(
  new URL("../features/ai-settings/RemoteModelDialog.tsx", import.meta.url),
  "utf8",
);
const entityIconSource = readFileSync(
  new URL("../features/ai-settings/AiEntityIcon.tsx", import.meta.url),
  "utf8",
);
const elementAdapterSource = readFileSync(
  new URL("../components/ui/Element.ts", import.meta.url),
  "utf8",
);
const paginationAdapterSource = readFileSync(
  new URL("../components/ui/ElementPagination.ts", import.meta.url),
  "utf8",
);
const paginationSource = readFileSync(
  new URL("../features/ai-settings/AiSettingsPagination.tsx", import.meta.url),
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

  it("模型供应商与模型池复用固定十条的分页组件", () => {
    expect(providersSource).toContain("<AiSettingsPagination");
    expect(providersSource).toContain("providerPage.items.map");
    expect(modelsSource).toContain("<AiSettingsPagination");
    expect(modelsSource).toContain("modelPage.items.map");
    expect(paginationAdapterSource).toContain("src/pagination/Pagination.js");
    expect(paginationSource).toContain("<ElementPagination");
    expect(paginationSource).not.toContain('from "antd"');
    expect(appStyles).toMatch(
      /settings-pagination \.el-pager li\.active[\s\S]*background:\s*var\(--settings-primary\);/,
    );
    expect(appStyles).toMatch(
      /settings-pagination \.el-pagination button:focus-visible[\s\S]*outline:[^;]*var\(--foreground\);/,
    );
    expect(appStyles).toMatch(
      /settings-pagination \.el-pager li[\s\S]*font-size:\s*var\(--text-sm\);/,
    );
    expect(appStyles).not.toMatch(
      /settings-pagination \.el-pager li[\s\S]{0,600}font:\s*inherit;/,
    );
  });

  it("设置功能区与外部侧栏等宽并使用无折叠的扁平分组", () => {
    expect(appStyles).toMatch(
      /\.settings-layout\s*\{[^}]*grid-template-columns:\s*var\(--sidebar-width\) minmax\(0, 1fr\);/s,
    );
    expect(settingsSource).toContain("const filteredNavigationGroups = settingsNavigationGroups");
    expect(settingsSource).not.toContain("settings-navigation__group-title");
    expect(settingsSource).not.toContain("settings-navigation__children");
  });

  it("菜单悬停与主操作使用设置页中性色令牌", () => {
    expect(tokens).toMatch(/--settings-navigation-background:\s*#f4f2f5;/);
    expect(tokens).toMatch(/--settings-navigation-hover:\s*#e9ebf1;/);
    expect(tokens).toMatch(/--settings-navigation-active:\s*#e9ebf1;/);
    expect(tokens).toMatch(/--settings-navigation-group-foreground:\s*#b1b0b3;/);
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

  it("设置导航直接过滤菜单项并保持简约返回入口", () => {
    expect(settingsSource).toContain("filteredNavigationGroups.map");
    expect(settingsSource).toContain('aria-label="搜索设置菜单"');
    expect(settingsSource).toContain('type="search"');
    expect(settingsSource).toContain("event.preventDefault()");
    expect(settingsSource).toContain("<ChevronLeft");
    expect(settingsSource).not.toContain("<ArrowLeft");
    expect(settingsSource).toContain('className="sr-only">返回设置前的工作页面');
    expect(settingsSource).toMatch(
      /<Button[\s\S]*?<ChevronLeft size=\{18\}[\s\S]*?<\/Button>\s*<h1 className="settings-navigation__title">设置<\/h1>/,
    );
    expect(appStyles).toMatch(
      /settings-navigation__header\s*\{[\s\S]*padding:\s*0 var\(--space-2\) var\(--space-2\);/,
    );
    expect(appStyles).not.toMatch(
      /settings-navigation__header\s*\{[^}]*border-bottom:/,
    );
    expect(appStyles).toMatch(
      /settings-navigation__back\.el-button\s*\{[\s\S]*width:\s*var\(--control-height-sm\);[\s\S]*height:\s*var\(--control-height-sm\);[\s\S]*transform:\s*translateX\(-5px\);/,
    );
    expect(appStyles).toMatch(
      /settings-navigation__title\s*\{[\s\S]*font-size:\s*var\(--text-lg\);/,
    );
    expect(appStyles).toMatch(
      /settings-navigation__label[\s\S]*padding:\s*5px var\(--space-3\);[\s\S]*color:\s*var\(--settings-navigation-group-foreground\);[\s\S]*font-size:\s*var\(--text-base\);/,
    );
    expect(appStyles).toMatch(
      /settings-navigation__search\s*\{[\s\S]*margin:\s*0;/,
    );
    expect(appStyles).toMatch(/settings-navigation__menu\s*\{[\s\S]*gap:\s*0;/);
    expect(appStyles).toMatch(
      /settings-navigation__item\.el-button\s*\{[\s\S]*font-size:\s*var\(--text-base\);/,
    );
    expect(appStyles).toMatch(
      /settings-navigation__item\.el-button\.is-active[\s\S]*font-weight:\s*var\(--weight-normal\);/,
    );
  });

  it("设置弹窗右上角统一使用无边框 SVG 关闭按钮", () => {
    for (const source of [providersSource, modelsSource, remoteModelsSource, entityIconSource]) {
      expect(source).toContain('className="settings-dialog-close"');
      expect(source).toContain('aria-label="关闭"');
      expect(source).toContain("<X size={16}");
    }
    expect(appStyles).toMatch(/\.settings-dialog-close\s*\{[\s\S]*border:\s*0;/);
  });

  it("删除操作统一消费浅红背景和红色前景令牌", () => {
    expect(appStyles).toMatch(
      /settings-action--delete\.el-button[\s\S]*color:\s*var\(--delete-action-foreground\);[\s\S]*background:\s*var\(--delete-action-background\);/,
    );
    expect(providersSource).toContain("settings-action--delete");
    expect(modelsSource).toContain("settings-action--delete");
  });

  it("模型分类与能力标签在深色主题使用深色表面和明亮前景", () => {
    const darkTokens = tokens.slice(tokens.indexOf('[data-theme="dark"]'));
    expect(modelsSource).toContain("data-model-category={model.category}");
    expect(modelsSource).toContain("data-model-capability={option.value}");
    expect(darkTokens).toContain("--model-tag-surface: var(--card);");
    expect(darkTokens).toContain("--model-tag-contrast-base: var(--foreground);");
    expect(darkTokens).not.toContain("--model-tag-surface: var(--foreground);");
    expect(appStyles).toMatch(
      /background:\s*color-mix\(in oklab, var\(--model-tag-accent\) 17%, var\(--model-tag-surface\)\);/,
    );
  });

  it("模型池表格每行显示两个能力标签，卡片每行显示三个", () => {
    expect(modelsSource).toContain("<colgroup>");
    expect(modelsSource).toContain('model-table-column--capabilities');
    expect(appStyles).toMatch(
      /\.settings-table--models\s*\{[^}]*min-width:\s*78rem;[^}]*table-layout:\s*fixed;/s,
    );
    expect(appStyles).toMatch(
      /\.settings-table--models \.model-capabilities\s*\{[^}]*grid-template-columns:\s*repeat\(2, max-content\);/s,
    );
    expect(appStyles).toMatch(
      /\.model-card \.model-capabilities\s*\{[^}]*grid-template-columns:\s*repeat\(3, max-content\);/s,
    );
    expect(appStyles).toMatch(
      /\.settings-table--models \.model-provider-cell small\s*\{[^}]*text-overflow:\s*ellipsis;[^}]*white-space:\s*nowrap;/s,
    );
  });

  it("AGENTS 规则固定 Element 优先级、主题和宽度约束", () => {
    expect(agentRules).toContain("设置页面的基础控件优先使用 [Element React]");
    expect(agentRules).toContain("设置页面不得直接沿用 Element 默认蓝色主题");
    expect(agentRules).toContain("设置页左侧功能区固定使用 `--sidebar-width`");
    expect(agentRules).toContain("`#eceaed`");
    expect(agentRules).toContain("禁止在 Windows CMD 与 WSL 之间复用或交替修改 `node_modules/`");
  });
});
