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
const modelFiltersSource = readFileSync(
  new URL("../features/ai-settings/ModelFilters.tsx", import.meta.url),
  "utf8",
);
const agentModelSource = readFileSync(
  new URL("../features/ai-settings/AgentModelSelector.tsx", import.meta.url),
  "utf8",
);
const webSearchSource = readFileSync(
  new URL("../features/ai-settings/WebSearchSettingsPage.tsx", import.meta.url),
  "utf8",
);
const aiGeneralSource = readFileSync(
  new URL("../features/ai-settings/AiGeneralSettingsPage.tsx", import.meta.url),
  "utf8",
);
const translationSource = readFileSync(
  new URL("../features/ai-settings/TranslationSettingsPage.tsx", import.meta.url),
  "utf8",
);
const parserEngineSource = readFileSync(
  new URL("../features/ai-settings/ParserEngineSettingsPage.tsx", import.meta.url),
  "utf8",
);
const sonnerSource = readFileSync(
  new URL("../components/ui/Sonner.tsx", import.meta.url),
  "utf8",
);
const webSearchFormSource = readFileSync(
  new URL("../features/ai-settings/web-search-form.ts", import.meta.url),
  "utf8",
);
const switchSource = readFileSync(
  new URL("../components/ui/Switch.tsx", import.meta.url),
  "utf8",
);
const appSource = readFileSync(new URL("../app/App.tsx", import.meta.url), "utf8");
const settingsRoutesSource = readFileSync(new URL("../features/ai-settings/pages.ts", import.meta.url), "utf8");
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
const settingsStyles = readFileSync(new URL("../styles/settings.css", import.meta.url), "utf8");
const settingsControls = readFileSync(new URL("../components/ui/Settings.tsx", import.meta.url), "utf8");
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
    expect(settingsSource).toContain("<SettingsRow");
    expect(settingsSource).toContain("<ToggleGroupItem");
    expect(providersSource).toContain("ElementButton as Button");
    expect(modelsSource).toContain("ElementButton as Button");
    expect(webSearchSource).toContain("ElementButton as Button");
    expect(webSearchSource).toContain("<SettingsEditor");
    expect(parserEngineSource).toContain("ElementButton as Button");
    expect(parserEngineSource).toContain("<SettingsEditor");
    expect(parserEngineSource).toContain("<ToggleGroup");
    expect(elementAdapterSource).toContain("src/button/Button.js");
    expect(elementAdapterSource).toContain("src/card/Card.js");
    expect(elementAdapterSource).toContain("src/radio/Radio.js");
    expect(elementAdapterSource).toContain(
      "ElementReactButton as unknown as ComponentType<ElementButtonProps>",
    );
    expect(elementAdapterSource).not.toMatch(/ElementReact(?:Alert|Input|Tag)/);
    expect(elementAdapterSource).not.toContain("function ElementButton");
  });

  it("联网搜索设置使用懒加载路由、固定供应商和 Radix 开关", () => {
    expect(settingsSource).toContain('label: "联网搜索"');
    expect(settingsSource).toContain('path: "/settings/ai/web-search"');
    expect(settingsRoutesSource).toContain("const WebSearchSettingsPage = lazy");
    expect(appSource).toContain('path="ai/web-search"');
    expect(webSearchFormSource).toContain('provider: "tavily"');
    expect(webSearchFormSource).toContain('provider: "serpApi"');
    expect(webSearchFormSource).toContain('provider: "exa"');
    expect(switchSource).toContain('Switch as SwitchPrimitive } from "radix-ui"');
    expect(webSearchSource).toContain("<Switch");
    expect(webSearchSource).not.toContain("useUiStore");
  });

  it("AI 通用设置使用懒加载路由并提供上下文压缩配置", () => {
    expect(settingsSource).toContain('label: "通用"');
    expect(settingsSource).toContain('path: "/settings/ai/general"');
    expect(settingsRoutesSource).toContain("const AiGeneralSettingsPage = lazy");
    expect(appSource).toContain('path="ai/general"');
    expect(aiGeneralSource).toContain("ElementButton as Button");
    expect(aiGeneralSource).toContain("<SettingsGroup");
    expect(aiGeneralSource).toContain("commands.getAiGeneralSettings");
    expect(aiGeneralSource).toContain("commands.updateAiGeneralSettings");
    expect(aiGeneralSource).toContain("默认 8000");
    expect(aiGeneralSource).toContain("/压缩");
    expect(aiGeneralSource).toContain("<SettingsNumberRow");
    expect(settingsControls).toContain('className="settings-field-control"');
    expect(settingsControls).toContain("onBlur=");
    expect(settingsControls).toContain('event.key === "Enter"');
    expect(settingsControls).toContain('event.key === "Escape"');
    expect(aiGeneralSource).not.toContain(">保存</Button>");
  });

  it("知识库分组收纳两项引擎，服务配置使用品牌图标并精简测试菜单", () => {
    const navigation = settingsSource.slice(settingsSource.indexOf("const settingsNavigationGroups"), settingsSource.indexOf("export function SettingsPage"));
    const [before, knowledge] = navigation.split('label: "知识库"');
    expect(before).not.toMatch(/向量数据库引擎|解析引擎/);
    expect(knowledge).toContain("向量数据库引擎");
    expect(knowledge).toContain("解析引擎");
    for (const source of [webSearchSource, translationSource]) {
      expect(source).toContain('label: "测试调用"');
      expect(source).not.toMatch(/测试已保存的配置（消耗额度）|已配置|后端仅返回掩码/);
      expect(source).toContain("<SettingsServiceIcon");
    }
  });

  it("解析引擎设置使用懒加载路由并覆盖 MarkItDown 与 MinerU 双模式", () => {
    expect(settingsSource).toContain('label: "解析引擎"');
    expect(settingsSource).toContain('path: "/settings/ai/parser-engines"');
    expect(settingsRoutesSource).toContain("const ParserEngineSettingsPage = lazy");
    expect(appSource).toContain('path="ai/parser-engines"');
    expect(parserEngineSource).toContain("commands.getParserEngineSettings");
    expect(parserEngineSource).toContain("commands.saveMarkitdownConfig");
    expect(parserEngineSource).toContain("useSettingsOperation");
    expect(parserEngineSource).toContain('kind: "markitdownTest"');
    expect(parserEngineSource).toContain('kind: "markitdownInstall"');
    expect(parserEngineSource).toContain('kind: "markitdownSamples"');
    expect(parserEngineSource).toContain("commands.saveMineruConfig");
    expect(parserEngineSource).toContain('kind: "mineruTest"');
    expect(parserEngineSource).toContain('kind: "mineruSample"');
    expect(parserEngineSource).toContain('type: "mineru"');
    expect(parserEngineSource).toContain("保存后清除 API Token");
    expect(parserEngineSource).toContain("<SettingsEntry");
  });

  it("联网搜索设置覆盖加载、错误、密钥保护、测试和范围边界", () => {
    expect(webSearchSource).toContain("settingsQuery.isLoading");
    expect(webSearchSource).toContain("settingsQuery.isError");
    expect(webSearchSource).toContain('type: "search"');
    expect(webSearchSource).toContain('type: "firecrawl"');
    expect(webSearchSource).toContain("eligibleDefaultProviders");
    expect(webSearchSource).toContain('probe.start({ kind: "searchTest"');
    expect(webSearchSource).toContain('probe.start({ kind: "firecrawlTest"');
    expect(webSearchSource).toContain("parseBoundedInteger(generalDraft.resultLimit, 1, 20)");
    expect(webSearchSource).toContain("firecrawlDraft.concurrency, 1, 10");
    expect(webSearchSource).toContain("firecrawlDraft.maxSourcesForLlm");
    expect(webSearchSource).toContain("<SettingsNumberRow");
    expect(appStyles).toMatch(
      /\.ui-switch\[data-state="checked"\]\s*\{[^}]*border-color:\s*var\(--settings-primary\);[^}]*color:\s*var\(--settings-primary-foreground\);[^}]*background:\s*var\(--settings-primary\);/s,
    );
    expect(appStyles).toMatch(
      /\.ui-switch__thumb\[data-state="checked"\]\s*\{[^}]*background:\s*var\(--settings-primary-foreground\);/s,
    );
    expect(webSearchSource).toContain("toast[kind](message)");
    expect(webSearchSource).not.toContain("settings-notice");
  });

  it("设置保存成功统一复用顶部居中的简约 Sonner Toast", () => {
    for (const source of [
      aiGeneralSource,
      providersSource,
      modelsSource,
      webSearchSource,
      translationSource,
      parserEngineSource,
    ]) {
      expect(source).toContain("showSaveSuccessToast");
    }
    expect(sonnerSource).toContain('position="top-center"');
    expect(sonnerSource).toContain("closeButton: false");
    expect(sonnerSource).toContain("duration: 1_800");
    expect(sonnerSource).toContain('toastOptions={{ ...toastOptions, className: toastClassName }}');
    expect(appStyles).toContain(
      '.app-toaster [data-sonner-toast].app-toast[data-styled="true"]',
    );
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
      /settings-pagination \.el-pager li\.active,[^}]*color:\s*var\(--settings-primary-foreground\);[^}]*background:\s*var\(--settings-primary\);/s,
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

  it("菜单悬停保持中性且新建、保存等主操作使用蓝色令牌", () => {
    expect(tokens).toMatch(/--settings-navigation-background:\s*#f4f2f5;/);
    expect(tokens).toMatch(/--settings-navigation-hover:\s*#eceaed;/);
    expect(tokens).toMatch(/--settings-navigation-active:\s*#e9ebf1;/);
    expect(tokens).toMatch(/--settings-navigation-group-foreground:\s*#b1b0b3;/);
    expect(tokens).toMatch(
      /\[data-theme="dark"\][\s\S]*--settings-navigation-hover:\s*var\(--muted\);/,
    );
    expect(tokens).toMatch(/--settings-primary:\s*var\(--primary\);/);
    expect(tokens).toMatch(/--settings-primary-hover:\s*var\(--primary-hover\);/);
    expect(tokens).toMatch(/--settings-primary-foreground:\s*var\(--primary-foreground\);/);
    expect(appStyles).toMatch(
      /\.settings-page \.settings-navigation__item\.el-button:hover,[\s\S]*background:\s*var\(--settings-navigation-hover\);/,
    );
    expect(appStyles).toMatch(
      /settings-action--primary\.el-button[\s\S]*background:\s*var\(--settings-primary\);/,
    );
    expect(providersSource).not.toContain("button button--primary");
    expect(modelsSource).not.toContain("button button--primary");
  });

  it("设置导航直接过滤设置项和说明并保持简约返回入口", () => {
    expect(settingsSource).toContain("filteredNavigationGroups.map");
    expect(settingsSource).toContain('aria-label="搜索设置项和说明"');
    expect(settingsSource).toContain('type="search"');
    expect(settingsSource).toContain("event.preventDefault()");
    expect(settingsSource).toContain("<ArrowLeft");
    expect(settingsSource).toContain("返回应用");
    expect(settingsSource).toContain("navigate(lastWorkPath)");
    expect(settingsSource).toContain("protection.request");
    expect(settingsSource).toContain("筛选设置分类");
    expect(settingsStyles).toMatch(/settings-navigation__items\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\)/);
    expect(settingsStyles).toMatch(/settings-navigation__item \[data-workspace-path\] small\s*\{[^}]*text-overflow: ellipsis/);
    expect(settingsStyles).toContain("var(--settings-content-width)");
    expect(settingsStyles).toContain("var(--settings-navigation-hover)");
    expect(appStyles).toContain(".settings-navigation__item.el-button.is-active");
  });

  it("设置页编辑输入框统一使用单层 1px 聚焦边框", () => {
    expect(appStyles).toMatch(
      /\.settings-page \.settings-field-control,[\s\S]*?border:\s*1px solid var\(--input\);/,
    );
    expect(appStyles).toMatch(
      /\.settings-page \.settings-field-control:focus,[^}]*border-color:\s*var\(--ring\);[^}]*outline:\s*0;/s,
    );
    expect(appStyles).toMatch(
      /\.search-field:has\(input:focus\)\s*\{[^}]*border-color:\s*var\(--ring\);[^}]*outline:\s*0;/s,
    );
    expect(appStyles).not.toMatch(/settings-field-control:hover/);
  });

  it("设置弹窗右上角统一使用无边框 SVG 关闭按钮", () => {
    for (const source of [providersSource, modelsSource, remoteModelsSource, entityIconSource]) {
      expect(source).toContain('<DialogCloseButton');
      expect(source).toContain('aria-label="关闭"');
    }
    expect(appStyles).toMatch(/\.icon-button\s*\{[^}]*border:\s*0;/);
  });

  it("设置弹窗底部按钮遵循全局确认、取消和删除语义", () => {
    expect(appStyles).toMatch(
      /\.dialog-content \.dialog-actions \.settings-action\.el-button \{[^}]*min-width:\s*80px;[^}]*height:\s*32px;[^}]*padding:\s*4px 11px;[^}]*border-radius:\s*6px;[^}]*font-size:\s*14px;[^}]*line-height:\s*22px;/s,
    );
    expect(appStyles).toMatch(
      /\.dialog-content \.dialog-actions \.settings-action\.settings-action--primary\.el-button \{[^}]*border-color:\s*transparent;[^}]*color:\s*var\(--dialog-action-foreground\);[^}]*background:\s*var\(--primary\);/s,
    );
    expect(appStyles).toMatch(
      /\.dialog-content \.dialog-actions \.settings-action\.settings-action--quiet\.el-button \{[^}]*border-color:\s*var\(--dialog-cancel-border\);[^}]*color:\s*var\(--dialog-cancel-foreground\);[^}]*background:\s*var\(--dialog-cancel-background\);/s,
    );
    expect(appStyles).toMatch(
      /\.dialog-content \.dialog-actions \.settings-action\.settings-action--delete\.el-button \{[^}]*border-color:\s*transparent;[^}]*color:\s*var\(--dialog-action-foreground\);[^}]*background:\s*var\(--dialog-delete-background\);/s,
    );
    for (const source of [providersSource, modelsSource]) {
      expect(source).toContain("settings-action--primary");
      expect(source).toContain("settings-action--quiet");
      expect(source).toContain("settings-action--delete");
    }
    expect(remoteModelsSource).toContain("settings-action--primary");
    expect(remoteModelsSource).toContain("settings-action--quiet");
    expect(entityIconSource).toContain('className="lobe-icon-dialog__footer dialog-actions"');
    expect(entityIconSource).toContain("settings-action--quiet");
  });

  it("设置页非弹窗删除操作继续消费浅红背景和红色前景令牌", () => {
    expect(appStyles).toMatch(
      /settings-action--delete\.el-button[\s\S]*color:\s*var\(--delete-action-foreground\);[\s\S]*background:\s*var\(--delete-action-background\);/,
    );
    expect(providersSource).toContain("settings-action--delete");
    expect(modelsSource).toContain("settings-action--delete");
  });

  it("模型分类与能力标签在深色主题使用深色表面和明亮前景", () => {
    const darkTokens = tokens.slice(tokens.indexOf('[data-theme="dark"]'));
    expect(modelsSource).toContain("data-model-category={model.category}");
    expect(modelsSource).toContain("<ModelCapabilityList");
    expect(agentModelSource).toContain("<ModelCapabilityList");
    expect(modelFiltersSource).toContain("data-model-capability={option.value}");
    expect(darkTokens).toContain("--model-tag-surface: var(--card);");
    expect(darkTokens).toContain("--model-tag-contrast-base: var(--foreground);");
    expect(darkTokens).not.toContain("--model-tag-surface: var(--foreground);");
    expect(appStyles).toMatch(
      /background:\s*color-mix\(in oklab, var\(--model-tag-accent\) 17%, var\(--model-tag-surface\)\);/,
    );
  });

  it("模型池保留排序和筛选，列表菜单与右键菜单共用操作", () => {
    expect(modelsSource).toContain("<SettingsEntry");
    expect(modelsSource).toContain("useSortableDrag(");
    expect(modelsSource).toContain("samePurposeCollisionDetection");
    expect(modelsSource).toContain("<ModelFilterPopover");
    expect(modelFiltersSource).toContain('aria-label="筛选模型"');
    expect(settingsControls).toContain("menu(ContextMenuItem, [editAction, ...actions])");
    expect(settingsControls).toContain("menu(DropdownMenuItem)");
    expect(modelsSource).toContain("<DragHandle");
    expect(appStyles).toContain(".icon-button:focus-visible");
    expect(settingsStyles).toContain("text-overflow: ellipsis");
  });

  it("协作模型选择器保留搜索、供应商、类型、共享筛选和沿用主模型", () => {
    expect(agentModelSource).toContain("<ModelSelectorInput");
    expect(agentModelSource).toContain('aria-label="按供应商筛选"');
    expect(agentModelSource).toContain('aria-label="按模型类型筛选"');
    expect(agentModelSource).toContain("<ModelFilterPopover");
    expect(agentModelSource).toContain("沿用主模型");
    expect(agentModelSource).toContain("pageItems(filteredModels, page)");
  });

  it("供应商列表只使用密钥状态，显示或复制操作才读取凭据", () => {
    expect(providersSource).toContain("provider.hasApiKey");
    expect(providersSource).toContain("copyProviderKey(provider.id)");
    expect(providersSource.slice(0, providersSource.indexOf("async function copyProviderKey"))).not.toContain("commands.revealAiProviderApiKey");
  });

  it("AGENTS 规则固定 Element 优先级、主题和宽度约束", () => {
    expect(agentRules).toContain("设置页面的基础控件优先使用 [Element React]");
    expect(agentRules).toContain("设置页面不得直接沿用 Element 默认蓝色主题");
    expect(agentRules).toContain("设置页左侧功能区固定使用 `--sidebar-width`");
    expect(agentRules).toContain("Switch 开启态和分页当前页统一使用 `--settings-primary`");
    expect(agentRules).toContain("`#eceaed`");
    expect(agentRules).toContain("禁止在 Windows CMD 与 WSL 之间复用或交替修改 `node_modules/`");
  });
});
