import {
  ArrowLeft,
  BarChart3,
  Bell,
  Bot,
  RefreshCw,
  Cpu,
  Bug,
  Info,
  Database,
  Globe2,
  Check,
  SlidersHorizontal,
  Monitor,
  Moon,
  Paintbrush,
  PanelLeft,
  PanelTop,
  Puzzle,
  ScanText,
  ServerCog,
  Settings2,
  Sun,
  Languages,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Navigate, Outlet, useLocation, useMatch, useNavigate } from "react-router-dom";
import { toast } from "sonner";

import { SearchField } from "../components/ui/SearchField";
import { locateSetting, matchSettingsPage, type SettingsMatch } from "./settings-search";
import { developerEntryKey, readDeveloperEntry } from "../lib/developer-entry";
import { beginUiNavigation } from "../lib/ui-performance";

import "element-theme-default/lib/button.css";
import "../styles/settings.css";
import {
  ElementButton as Button,
  SettingsFooterTarget,
  TextEntryDialog,
  showSaveSuccessToast,
  ToggleGroup,
  ToggleGroupItem,
  SettingsRow,
  SettingsGroup,
  Switch,
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from "../components/ui";
import { useUiStore, type NavigationLayout, type ThemePreference } from "../stores/ui-store";
import { useWorkspaceTabsStore } from "../stores/workspace-tabs-store";
import {
  recordSettingsInput, useDetachedSettings, usePageScroll, usePageValue, useSettingsResidency, useWorkspaceLease, useWorkspaceVisible,
} from "../lib/workspace-resources";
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
    label: "垂直",
    description: "在窗口左侧完整显示功能分组与工具入口。",
    icon: PanelLeft,
  },
  {
    value: "horizontal",
    label: "水平",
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
      { icon: Bell, label: "通知", path: "/settings/notifications" },
      { icon: Bug, label: "开发者模式", path: "/settings/developer" },
      { icon: Info, label: "关于", path: "/settings/about" },
    ],
  },
  {
    label: "AI",
    items: [
      { icon: Settings2, label: "通用", path: "/settings/ai/general" },
      { icon: Bot, label: "智能体配置", path: "/settings/ai/agent" },
      { icon: BarChart3, label: "使用分析", path: "/settings/ai/usage" },
      { icon: ServerCog, label: "模型供应商", path: "/settings/ai/providers" },
      { icon: Cpu, label: "模型池", path: "/settings/ai/models" },
      { icon: Puzzle, label: "插件", path: "/settings/ai/plugins" },
      { icon: Globe2, label: "联网搜索", path: "/settings/ai/web-search" },
      { icon: Languages, label: "翻译配置", path: "/settings/ai/translation" },
    ],
  },
  {
    label: "知识库",
    items: [
      { icon: Database, label: "向量数据库引擎", path: "/settings/ai/vector-databases" },
      { icon: ScanText, label: "解析引擎", path: "/settings/ai/parser-engines" },
    ],
  },
] as const;

type DeveloperEntry = "locked" | "prompt" | "verifying" | "unlocked";

async function matchesDeveloperPassword(password: string) {
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(password), "PBKDF2", false, ["deriveBits"]);
  const digest = await crypto.subtle.deriveBits({
    name: "PBKDF2",
    hash: "SHA-256",
    iterations: 600_000,
    salt: Uint8Array.from(atob("egioVuzfgt50FIBOnNIRzg=="), char => char.charCodeAt(0)),
  }, key, 256);
  return btoa(String.fromCharCode(...new Uint8Array(digest))) === "6iE8yUCsbSDap8l16pa5IEyq40C/m3O8S0OYDheVCug=";
}

export function SettingsPage() {
  const protection = useWorkspaceProtection();
  const location = useLocation();
  const navigate = useNavigate();
  const lastWorkPath = useWorkspaceTabsStore((state) => state.lastWorkPath);
  const developerRoute = useMatch("/settings/developer");
  const [entry, setEntry] = useState<DeveloperEntry>(readDeveloperEntry);
  const aboutClicks = useRef(0);
  const [menuSearch, setMenuSearch] = useState("");
  const [category, setCategory] = usePageValue(location.pathname, "navCategory", "全部");
  const [footer, setFooter] = useState<HTMLDivElement | null>(null);
  const content = useRef<HTMLDivElement>(null);
  const visible = useWorkspaceVisible();
  const detached = useDetachedSettings(location.pathname);
  useWorkspaceLease(location.pathname, menuSearch !== "" || entry === "prompt", "dirty");
  useWorkspaceLease(location.pathname, entry === "verifying", "pending");
  usePageScroll(location.pathname, "scrollTop", content);
  useEffect(() => {
    if (!visible) return;
    const target: unknown = location.state?.settingTarget;
    if (content.current && typeof target === "string" && target) {
      return locateSetting(content.current, target);
    }
  }, [location.key, location.state, visible]);

  useEffect(() => {
    if (!visible || location.pathname !== "/settings/about") aboutClicks.current = 0;
  }, [location.pathname, visible]);

  const unlockDeveloperEntry = async (password: string) => {
    setEntry("verifying");
    try {
      const matches = await matchesDeveloperPassword(password);
      if (!content.current) return;
      if (!matches) {
        setEntry("prompt");
        toast.error("密码错误，请重试");
        return;
      }
      localStorage.setItem(developerEntryKey, "unlocked");
      setEntry("unlocked");
      setMenuSearch("");
      showSaveSuccessToast("已显示开发者模式入口");
    } catch {
      setEntry("prompt");
      toast.error("无法验证或保存开发者模式入口，请重试");
    }
  };

  if (developerRoute && entry !== "unlocked") return <Navigate replace to="/settings/about" />;

  const openSetting = (match: SettingsMatch) => {
    void protection.request([location.pathname], () => {
      beginUiNavigation(match.path.split("?")[0]!);
      navigate(match.path, { state: { settingTarget: match.target } });
    }, "navigate");
  };
  const filteredNavigationGroups = settingsNavigationGroups
    .filter((group) => category === "全部" || group.label === category)
    .map((group) => ({
      ...group,
      items: group.items.flatMap((item) => {
        if (item.path === "/settings/developer" && entry !== "unlocked") return [];
        const match = matchSettingsPage(group.label, item.label, item.path, menuSearch);
        return match ? [{ ...item, match }] : [];
      }).sort((a, b) => b.match.priority - a.match.priority),
    }))
    .filter((group) => group.items.length > 0)
    .sort((a, b) => b.items[0]!.match.priority - a.items[0]!.match.priority);

  return (
    <div className="settings-page" onClickCapture={event => {
      if (entry !== "locked") return;
      const about = event.target instanceof Element &&
        event.target.closest('#about-heading button, button:has([data-workspace-path="/settings/about"])');
      aboutClicks.current = about ? aboutClicks.current + 1 : 0;
      if (aboutClicks.current === 5) {
        aboutClicks.current = 0;
        setEntry("prompt");
      }
    }}>
      <section className="settings-layout" aria-label="系统自定义设置">
        <aside className="settings-navigation">
          <header className="settings-navigation__header">
            <Button
              className="settings-navigation__back"
              type="text"
              onClick={() =>
                void protection.request([location.pathname], () => navigate(lastWorkPath), "navigate")
              }
            >
              <span className="sr-only">返回设置前的工作页面</span>
              <ArrowLeft size={17} aria-hidden="true" />
              返回应用
            </Button>
            <h1 className="sr-only">设置</h1>
          </header>
          <form
            className="settings-navigation__search"
            role="search"
            onSubmit={(event) => event.preventDefault()}
          >
            <SearchField
              aria-label="搜索设置项和说明"
              autoComplete="off"
              placeholder="搜索设置"
              spellCheck={false}
              type="search"
              value={menuSearch}
              onValueChange={setMenuSearch}
              onKeyDown={(event) => {
                if (event.key !== "Enter" || event.nativeEvent.isComposing || event.repeat) return;
                event.preventDefault();
                const first = filteredNavigationGroups[0]?.items[0];
                if (first && menuSearch.trim()) openSetting(first.match);
              }}
            />
            <DropdownMenu>
              <DropdownMenuTrigger
                className="settings-icon"
                aria-label={"筛选设置分类，当前" + category}
                data-filtered={category !== "全部"}
              >
                <SlidersHorizontal size={16} />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start">
                {["全部", ...settingsNavigationGroups.map((group) => group.label)].map((label) => (
                  <DropdownMenuItem key={label} onSelect={() => setCategory(label)}>
                    {label}
                    {category === label && <Check size={15} />}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          </form>
          <nav className="settings-navigation__menu" aria-label="设置分类">
            {filteredNavigationGroups.map((group) => (
              <div className="settings-navigation__group" key={group.label}>
                <p className="settings-navigation__label">{group.label}</p>
                <div className="settings-navigation__items">
                  {group.items.map((item) => {
                    const isActive = location.pathname === item.path ||
                      (location.pathname === "/settings/ai/mcp-market" && item.path === "/settings/ai/plugins");

                    return (
                      <Button
                        className={
                          isActive ? "settings-navigation__item is-active" : "settings-navigation__item"
                        }
                        key={item.path}
                        type="text"
                        onClick={() => {
                          if (isActive && item.path === "/settings/about" && !item.match.target) return;
                          openSetting(item.match);
                        }}
                      >
                        <item.icon size={16} aria-hidden="true" />
                        <span data-workspace-path={item.path} aria-current={isActive ? "page" : undefined}>
                          {item.label}
                          {item.match.excerpt && <small title={item.match.text}>{item.match.excerpt}</small>}
                        </span>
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

        <div className="settings-pane">
          <div className="settings-content" ref={content} onChangeCapture={() => recordSettingsInput(location.pathname)}>
            <div className="settings-column">
              <SettingsFooterTarget.Provider value={footer}>
                {!detached && <Outlet />}
              </SettingsFooterTarget.Provider>
            </div>
          </div>
          <div className="settings-footer" ref={setFooter} />
        </div>
      </section>
      {(entry === "prompt" || entry === "verifying") && (
        <TextEntryDialog open password title="显示开发者模式入口" label="密码"
          pending={entry === "verifying"} onOpenChange={open => { if (!open) setEntry("locked"); }}
          onConfirm={unlockDeveloperEntry} />
      )}
    </div>
  );
}

export function AppearanceSettingsPage() {
  useSettingsResidency("/settings/appearance", "clean");
  const theme = useUiStore((state) => state.theme);
  const setTheme = useUiStore((state) => state.setTheme);
  const navigationLayout = useUiStore((state) => state.navigationLayout);
  const setNavigationLayout = useUiStore((state) => state.setNavigationLayout);
  const workspaceTabsEnabled = useUiStore((state) => state.workspaceTabsEnabled);
  const setWorkspaceTabsEnabled = useUiStore((state) => state.setWorkspaceTabsEnabled);
  return (
    <section className="appearance-section" aria-labelledby="appearance-heading">
      <div className="setting-description">
        <h2 id="appearance-heading">外观</h2>
        <p>外观设置立即生效，下次启动时继续使用。</p>
      </div>

      <SettingsGroup title="主题">
        <SettingsRow
          title="界面主题"
          description={themeOptions.find((option) => option.value === theme)?.description}
        >
          <ToggleGroup
            variant="plain"
            className="settings-thumbnails"
            type="single"
            value={theme}
            aria-label="界面主题"
            onValueChange={(value) => {
              const option = themeOptions.find((item) => item.value === value);
              if (option) setTheme(option.value);
            }}
          >
            {themeOptions.map((option) => (
              <ToggleGroupItem key={option.value} value={option.value}>
                <span aria-hidden="true" className={"settings-mini " + option.value}>
                  <i />
                  <b />
                  <em />
                  <option.icon size={14} />
                </span>
                {option.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </SettingsRow>
      </SettingsGroup>
      <SettingsGroup title="布局">
        <SettingsRow
          title="功能区布局"
          description={navigationLayoutOptions.find((option) => option.value === navigationLayout)?.description}
        >
          <ToggleGroup
            variant="plain"
            className="settings-layout-options"
            type="single"
            value={navigationLayout}
            aria-label="功能区布局"
            onValueChange={(value) => {
              const option = navigationLayoutOptions.find((item) => item.value === value);
              if (option) setNavigationLayout(option.value);
            }}
          >
            {navigationLayoutOptions.map((option) => (
              <ToggleGroupItem key={option.value} value={option.value}>
                <option.icon size={16} />
                {option.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </SettingsRow>
        <SettingsRow
          title="使用标签页"
          description="关闭后，通过功能区切换页面，已打开的页面会保留。"
        >
          <Switch
            aria-label="使用标签页"
            checked={workspaceTabsEnabled}
            onCheckedChange={setWorkspaceTabsEnabled}
          />
        </SettingsRow>
      </SettingsGroup>
    </section>
  );
}
