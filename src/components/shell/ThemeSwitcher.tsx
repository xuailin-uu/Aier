import { Monitor, Moon, Sun, type LucideIcon } from "lucide-react";

import { useUiStore, type ThemePreference } from "../../stores/ui-store";

type ThemeOption = {
  icon: LucideIcon;
  label: string;
  value: ThemePreference;
};

const themeOptions: readonly ThemeOption[] = [
  { value: "system", label: "跟随系统", icon: Monitor },
  { value: "light", label: "浅色模式", icon: Sun },
  { value: "dark", label: "深色模式", icon: Moon },
];

export function ThemeSwitcher() {
  const theme = useUiStore((state) => state.theme);
  const setTheme = useUiStore((state) => state.setTheme);

  return (
    <div
      className="sidebar-theme-switcher"
      data-theme={theme}
      role="radiogroup"
      aria-label="界面主题"
    >
      <span className="sidebar-theme-switcher__indicator" aria-hidden="true" />
      {themeOptions.map((option) => {
        const isActive = theme === option.value;
        const Icon = option.icon;

        return (
          <button
            className="sidebar-theme-switcher__option"
            data-active={isActive}
            key={option.value}
            type="button"
            role="radio"
            aria-checked={isActive}
            aria-label={`切换到${option.label}`}
            title={option.label}
            onClick={() => setTheme(option.value)}
          >
            <Icon size={16} aria-hidden="true" />
          </button>
        );
      })}
    </div>
  );
}
