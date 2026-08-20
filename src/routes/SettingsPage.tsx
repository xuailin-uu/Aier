import {
  ArrowLeft,
  Check,
  ChevronDown,
  Cpu,
  Monitor,
  Moon,
  Paintbrush,
  ServerCog,
  Sun,
  type LucideIcon,
} from "lucide-react";
import { Link, NavLink, Outlet, useLocation } from "react-router-dom";

import { useUiStore, type ThemePreference } from "../stores/ui-store";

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

function settingsLinkClass({ isActive }: { isActive: boolean }): string {
  return isActive ? "settings-navigation__item is-active" : "settings-navigation__item";
}

export function SettingsPage() {
  const location = useLocation();
  const aiExpanded = location.pathname.startsWith("/settings/ai/");

  return (
    <div className="settings-page">
      <section className="settings-layout" aria-label="系统自定义设置">
        <aside className="settings-navigation">
          <header className="settings-navigation__header">
            <Link
              className="settings-navigation__back"
              to="/workbench"
              aria-label="返回工作台"
              title="返回工作台"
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

  return (
    <section className="appearance-section" aria-labelledby="appearance-heading">
      <div className="setting-description">
        <h2 id="appearance-heading">外观</h2>
        <p>主题更改会立即应用，并在下次启动时继续使用。</p>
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
    </section>
  );
}
