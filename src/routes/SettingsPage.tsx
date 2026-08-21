import {
  ArrowLeft,
  Check,
  ChevronDown,
  Cpu,
  Monitor,
  Moon,
  Paintbrush,
  PanelLeft,
  PanelTop,
  ServerCog,
  Sun,
  type LucideIcon,
} from "lucide-react";
import { Link, NavLink, Outlet, useLocation } from "react-router-dom";

import { routeLabels } from "../lib/workspace-navigation";
import {
  useUiStore,
  type NavigationLayout,
  type ThemePreference,
} from "../stores/ui-store";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";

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
    description: "在窗口左侧展开功能分组，可折叠为图标栏。",
    icon: PanelLeft,
  },
  {
    value: "horizontal",
    label: "水平功能区",
    description: "在窗口顶部排列一级功能，移入后展开对应工具菜单。",
    icon: PanelTop,
  },
];

function settingsLinkClass({ isActive }: { isActive: boolean }): string {
  return isActive ? "settings-navigation__item is-active" : "settings-navigation__item";
}

export function SettingsPage() {
  const location = useLocation();
  const aiExpanded = location.pathname.startsWith("/settings/ai/");
  const lastWorkPath = useWorkspaceTabsStore((state) => state.lastWorkPath);
  const returnLabel = routeLabels.get(lastWorkPath) ?? "上一工作页面";

  return (
    <div className="settings-page">
      <section className="settings-layout" aria-label="系统自定义设置">
        <aside className="settings-navigation">
          <header className="settings-navigation__header">
            <Link
              className="settings-navigation__back"
              to={lastWorkPath}
              aria-label={`返回${returnLabel}`}
              title={`返回${returnLabel}`}
            >
              <ArrowLeft size={16} aria-hidden="true" />
            </Link>
            <h1>设置</h1>
          </header>
          <p className="settings-navigation__label">设置项</p>
          <nav aria-label="设置分类">
            <NavLink className={settingsLinkClass} to="/settings/appearance">
              <Paintbrush size={16} aria-hidden="true" />
              <span>外观</span>
            </NavLink>
            <div className="settings-navigation__group">
              <div
                className={
                  aiExpanded
                    ? "settings-navigation__group-title is-active"
                    : "settings-navigation__group-title"
                }
              >
                <Cpu size={16} aria-hidden="true" />
                <span>AI</span>
                <ChevronDown size={14} aria-hidden="true" />
              </div>
              <div className="settings-navigation__children">
                <NavLink className={settingsLinkClass} to="/settings/ai/providers">
                  <ServerCog size={15} aria-hidden="true" />
                  <span>模型供应商</span>
                </NavLink>
                <NavLink className={settingsLinkClass} to="/settings/ai/models">
                  <Cpu size={15} aria-hidden="true" />
                  <span>模型池</span>
                </NavLink>
              </div>
            </div>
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

      <div className="appearance-setting-group" aria-labelledby="theme-setting-heading">
        <div className="appearance-setting-group__heading">
          <h3 id="theme-setting-heading">界面主题</h3>
          <p>选择跟随系统，或固定使用浅色、深色模式。</p>
        </div>
        <div className="theme-options" role="group" aria-label="界面主题">
          {themeOptions.map((option) => {
            const isSelected = theme === option.value;

            return (
              <button
                className={isSelected ? "theme-option is-selected" : "theme-option"}
                type="button"
                aria-pressed={isSelected}
                onClick={() => setTheme(option.value)}
                key={option.value}
              >
                <span className="theme-option__icon" aria-hidden="true">
                  <option.icon size={18} />
                </span>
                <span className="theme-option__content">
                  <strong>{option.label}</strong>
                  <span>{option.description}</span>
                </span>
                {isSelected && (
                  <Check className="theme-option__check" size={16} aria-hidden="true" />
                )}
              </button>
            );
          })}
        </div>
      </div>

      <div className="appearance-setting-group" aria-labelledby="navigation-layout-heading">
        <div className="appearance-setting-group__heading">
          <h3 id="navigation-layout-heading">功能区布局</h3>
          <p>垂直与水平布局使用同一组功能入口和已打开标签页。</p>
        </div>
        <div className="layout-options" role="group" aria-label="功能区布局">
          {navigationLayoutOptions.map((option) => {
            const isSelected = navigationLayout === option.value;

            return (
              <button
                className={isSelected ? "theme-option is-selected" : "theme-option"}
                type="button"
                aria-pressed={isSelected}
                onClick={() => setNavigationLayout(option.value)}
                key={option.value}
              >
                <span className="theme-option__icon" aria-hidden="true">
                  <option.icon size={18} />
                </span>
                <span className="theme-option__content">
                  <strong>{option.label}</strong>
                  <span>{option.description}</span>
                </span>
                {isSelected && (
                  <Check className="theme-option__check" size={16} aria-hidden="true" />
                )}
              </button>
            );
          })}
        </div>
      </div>
    </section>
  );
}
