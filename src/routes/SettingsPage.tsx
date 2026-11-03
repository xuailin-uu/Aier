import {
  ChevronLeft,
  RefreshCw,
  Cpu,
  Database,
  Globe2,
  Monitor,
  Moon,
  Paintbrush,
  PanelLeft,
  PanelTop,
  Puzzle,
  Search,
  ScanText,
  ServerCog,
  Store,
  Settings2,
  Sun,
  Languages,
  type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { Outlet, useLocation, useNavigate } from "react-router-dom";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";
import "element-theme-default/lib/radio.css";

import {
  ElementButton as Button,
  ElementCard as Card,
  ElementRadio as Radio,
} from "../components/ui";
import {
  useUiStore,
  type NavigationLayout,
  type ThemePreference,
} from "../stores/ui-store";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";
import { useWorkspaceProtection } from "../components/shell/WorkspaceProtection";

type ThemeOption = {
  description: string;
  icon: LucideIcon;
  label: string;
  value: ThemePreference;
};

const themeOptions: readonly ThemeOption[] = [
  {
    value: "system",
    label: "跟随系统",
    description: "自动匹配 Windows 当前的颜色模式。",
    icon: Monitor,
  },
  {
    value: "light",
    label: "浅色模式",
    description: "使用明亮背景与深色文字。",
    icon: Sun,
  },
  {
    value: "dark",
    label: "深色模式",
    description: "使用深色背景，适合弱光环境。",
    icon: Moon,
  },
];

type NavigationLayoutOption = {
  description: string;
  icon: LucideIcon;
  label: string;
  value: NavigationLayout;
};

const navigationLayoutOptions: readonly NavigationLayoutOption[] = [
  {
    value: "vertical",
    label: "垂直功能区",
    description: "在窗口左侧完整显示功能分组与工具入口。",
    icon: PanelLeft,
  },
  {
    value: "horizontal",
    label: "水平功能区",
    description: "在窗口顶部排列一级功能，移入后展开对应工具菜单。",
    icon: PanelTop,
  },
];

const settingsNavigationGroups = [
  {
    label: "通用",
    items: [
      { icon: Paintbrush, label: "外观", path: "/settings/appearance" },
      { icon: RefreshCw, label: "同步", path: "/settings/sync" },
    ],
  },
  {
    label: "AI",
    items: [
      { icon: Settings2, label: "通用", path: "/settings/ai/general" },
      { icon: ServerCog, label: "模型供应商", path: "/settings/ai/providers" },
      { icon: Cpu, label: "模型池", path: "/settings/ai/models" },
      { icon: Database, label: "向量数据库引擎", path: "/settings/ai/vector-databases" },
      { icon: ScanText, label: "解析引擎", path: "/settings/ai/parser-engines" },
      { icon: Store, label: "MCP 市场", path: "/settings/ai/mcp-market" },
      { icon: Puzzle, label: "插件", path: "/settings/ai/plugins" },
      { icon: Globe2, label: "联网搜索", path: "/settings/ai/web-search" },
      { icon: Languages, label: "翻译配置", path: "/settings/ai/translation" },
    ],
  },
] as const;

export function SettingsPage() {
  const protection = useWorkspaceProtection();
  const location = useLocation();
  const navigate = useNavigate();
  const lastWorkPath = useWorkspaceTabsStore((state) => state.lastWorkPath);
  const [menuSearch, setMenuSearch] = useState("");
  const normalizedMenuSearch = menuSearch.trim().toLocaleLowerCase();
  const filteredNavigationGroups = settingsNavigationGroups
    .map((group) => ({
      ...group,
      items: group.items.filter((item) =>
        item.label.toLocaleLowerCase().includes(normalizedMenuSearch),
      ),
    }))
    .filter((group) => group.items.length > 0);

  return (
    <div className="settings-page">
      <section className="settings-layout" aria-label="系统自定义设置">
        <aside className="settings-navigation">
          <header className="settings-navigation__header">
            <Button
              className="settings-navigation__back"
              type="text"
              onClick={() => void protection.request([location.pathname], () => navigate(lastWorkPath), "navigate")}
            >
              <span className="sr-only">返回设置前的工作页面</span>
              <ChevronLeft size={18} aria-hidden="true" />
            </Button>
            <h1 className="settings-navigation__title">设置</h1>
          </header>
          <form
            className="settings-navigation__search"
            role="search"
            onSubmit={(event) => event.preventDefault()}
          >
            <label className="search-field settings-navigation__search-field">
              <Search size={15} aria-hidden="true" />
              <input
                aria-label="搜索设置菜单"
                autoComplete="off"
                placeholder="搜索设置"
                spellCheck={false}
                type="search"
                value={menuSearch}
                onChange={(event) => setMenuSearch(event.target.value)}
              />
            </label>
          </form>
          <nav className="settings-navigation__menu" aria-label="设置分类">
            {filteredNavigationGroups.map((group) => (
              <div className="settings-navigation__group" key={group.label}>
                <p className="settings-navigation__label">{group.label}</p>
                <div className="settings-navigation__items">
                  {group.items.map((item) => {
                    const isActive = location.pathname === item.path;

                    return (
                      <Button
                        className={
                          isActive
                            ? "settings-navigation__item is-active"
                            : "settings-navigation__item"
                        }
                        key={item.path}
                        data-workspace-path={item.path}
                        type="text"
                        onClick={() => void protection.request([location.pathname], () => navigate(item.path), "navigate")}
                      >
                        <item.icon size={16} aria-hidden="true" />
                        {item.label}
                      </Button>
                    );
                  })}
                </div>
              </div>
            ))}
            {filteredNavigationGroups.length === 0 && (
              <p className="settings-navigation__empty" role="status">
                未找到设置项
              </p>
            )}
          </nav>
        </aside>

        <div className="settings-content">
          <Outlet />
        </div>
      </section>
    </div>
  );
}

export function AppearanceSettingsPage() {
  const theme = useUiStore((state) => state.theme);
  const setTheme = useUiStore((state) => state.setTheme);
  const navigationLayout = useUiStore((state) => state.navigationLayout);
  const setNavigationLayout = useUiStore((state) => state.setNavigationLayout);

  return (
    <section className="appearance-section" aria-labelledby="appearance-heading">
      <div className="setting-description">
        <h2 id="appearance-heading">外观</h2>
        <p>主题与功能区布局会立即应用，并在下次启动时继续使用。</p>
      </div>

      <Card
        className="appearance-setting-card"
        bodyStyle={{ padding: "var(--space-4)" }}
        header={(
          <div className="appearance-setting-group__heading">
            <h3 id="theme-setting-heading">界面主题</h3>
            <p>选择跟随系统，或固定使用浅色、深色模式。</p>
          </div>
        )}
      >
        <div className="theme-options" role="group" aria-label="界面主题">
          {themeOptions.map((option) => {
            const isSelected = theme === option.value;

            return (
              <Radio
                checked={isSelected}
                className={isSelected ? "theme-option is-selected" : "theme-option"}
                key={option.value}
                value={option.value}
                onChange={() => setTheme(option.value)}
              >
                <span className="theme-option__icon" aria-hidden="true">
                  <option.icon size={18} />
                </span>
                <span className="theme-option__content">
                  <strong>{option.label}</strong>
                  <span>{option.description}</span>
                </span>
              </Radio>
            );
          })}
        </div>
      </Card>

      <Card
        className="appearance-setting-card"
        bodyStyle={{ padding: "var(--space-4)" }}
        header={(
          <div className="appearance-setting-group__heading">
            <h3 id="navigation-layout-heading">功能区布局</h3>
            <p>垂直与水平布局使用同一组功能入口和已打开标签页。</p>
          </div>
        )}
      >
        <div className="layout-options" role="group" aria-label="功能区布局">
          {navigationLayoutOptions.map((option) => {
            const isSelected = navigationLayout === option.value;

            return (
              <Radio
                checked={isSelected}
                className={isSelected ? "theme-option is-selected" : "theme-option"}
                key={option.value}
                value={option.value}
                onChange={() => setNavigationLayout(option.value)}
              >
                <span className="theme-option__icon" aria-hidden="true">
                  <option.icon size={18} />
                </span>
                <span className="theme-option__content">
                  <strong>{option.label}</strong>
                  <span>{option.description}</span>
                </span>
              </Radio>
            );
          })}
        </div>
      </Card>
    </section>
  );
}
