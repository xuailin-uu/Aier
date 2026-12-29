import {
  usePageScroll, usePageValue, useSettingsResidency, useWorkspaceLease, useWorkspaceVisible,
} from "../../lib/workspace-resources";
import { SearchField } from "../../components/ui/SearchField";
import { skillDisplayName, stripUserSkillPrefix } from "../../lib/agent/skill-display";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import {
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { isTauri } from "@tauri-apps/api/core";
import { toast } from "sonner";
import ConfigProvider from "antd/es/config-provider";
import InputNumber from "antd/es/input-number";
import Skeleton from "antd/es/skeleton";
import { Collapsible, Dialog, ScrollArea } from "radix-ui";
import { useLocation, useNavigate } from "react-router-dom";
import { Icon, type IconifyIcon } from "@iconify/react";
import pythonIcon from "@iconify/icons-vscode-icons/file-type-python";
import typescriptIcon from "@iconify/icons-vscode-icons/file-type-typescript";
import javascriptIcon from "@iconify/icons-vscode-icons/file-type-js";
import rustIcon from "@iconify/icons-vscode-icons/file-type-rust";
import goIcon from "@iconify/icons-vscode-icons/file-type-go";
import javaIcon from "@iconify/icons-vscode-icons/file-type-java";
import shellIcon from "@iconify/icons-vscode-icons/file-type-shell";
import cppIcon from "@iconify/icons-vscode-icons/file-type-cpp";
import csharpIcon from "@iconify/icons-vscode-icons/file-type-csharp";
import {
  ArrowLeft,
  BadgeCheck,
  BookOpenText,
  Check,
  ChevronRight,
  Clock3,
  Cloud,
  Code2,
  Download,
  Files,
  Hammer,
  History,
  Inbox,
  Laptop,
  ListChecks,
  LoaderCircle,
  MessageSquareQuote,
  Scale,
  Search,
  Server,
  SlidersHorizontal,
  Square,
  Star,
  Store,
  Waypoints,
} from "lucide-react";

import { MarkdownPreview } from "../../components/markdown";
import {
  ElementButton as Button,
  ElementCard as Card,
  ElementPagination,
  Popover, PopoverContent, PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  ToggleGroup,
  ToggleGroupItem,
} from "../../components/ui";
import type {
  McpMarketDetail_Serialize as McpMarketDetail,
  McpMarketItem_Serialize as McpMarketItem,
  McpMarketPrompt,
  McpMarketResource,
  McpMarketSkill,
  McpMarketSort,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { AiEntityIcon, serviceBrand } from "./AiEntityIcon";
import { McpRepositoryIcon } from "./McpRepositoryIcon";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import { McpInstallPanel, useDetachedInstall } from "./McpInstallDialog";
import {
  aggregateMarketCategoryCounts,
  defaultMarketSort,
  emptyMarketCategoryCounts,
  formatMarketCount,
  formatMarketDate,
  formatMarketReleaseDate,
  marketCategories,
  marketCategoryLabel,
  marketServiceTypeLabel,
  marketServiceTypes,
  marketSortOptions,
  normalizeMarketServiceType,
  safeMarketUrl,
  type MarketCategoryId,
  type MarketServiceType,
} from "./mcp-market-config";
import {
  loadMarketCategoryCounts,
  createMarketRequests,
  loadMappedMarketPage,
  loadMarketCatalog,
  marketPageSizeLimit,
  marketQueryOptions as queryOptions,
  retainMarketQueries,
} from "./mcp-market-query";
import "element-theme-default/lib/icon.css";
import "element-theme-default/lib/pagination.css";
import "./mcp-market.css";

const marketQueryPrefix = ["mcp-market"] as const;

const marketSkeletonTheme = {
  components: {
    Skeleton: {
      gradientFromColor: "var(--muted)",
      gradientToColor: "var(--border-subtle)",
    },
  },
};

function MarketCardSkeletons({ columns }: { columns: number }) {
  return (
    <ConfigProvider theme={marketSkeletonTheme}>
      <div className="mcp-market__skeleton-grid" role="status" style={{ gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }}>
        <span className="sr-only">正在加载 MCP 服务</span>
        {Array.from({ length: columns * 3 }, (_, index) => (
          <div key={index} aria-hidden="true">
            <Card className="mcp-market__card mcp-market__skeleton-card" bodyStyle={{ padding: 0 }}>
              <div className="mcp-market__card-main">
                <div className="mcp-market__card-heading">
                  <Skeleton.Avatar active shape="square" className="mcp-market__skeleton-avatar" />
                  <div className="mcp-market__skeleton-lines">
                    <Skeleton.Input active block size="small" style={{ width: "75%" }} />
                    <Skeleton.Input active block size="small" style={{ width: "45%" }} />
                  </div>
                </div>
                <div className="mcp-market__badges">
                  <Skeleton.Input active size="small" style={{ width: "6rem" }} />
                </div>
                <div className="mcp-market__description mcp-market__skeleton-lines">
                  <Skeleton.Input active block size="small" />
                  <Skeleton.Input active block size="small" />
                  <Skeleton.Input active block size="small" style={{ width: "65%" }} />
                </div>
                <div className="mcp-market__card-context">
                  <Skeleton.Input active size="small" style={{ width: "5rem" }} />
                  <Skeleton.Input active size="small" style={{ width: "4rem" }} />
                </div>
              </div>
              <div className="mcp-market__card-footer">
                <Skeleton.Input active size="small" style={{ width: "5rem" }} />
                <Skeleton.Input active size="small" style={{ width: "3rem" }} />
              </div>
            </Card>
          </div>
        ))}
      </div>
    </ConfigProvider>
  );
}

const marketLanguageIcons: Readonly<Record<string, IconifyIcon>> = {
  python: pythonIcon,
  typescript: typescriptIcon,
  javascript: javascriptIcon,
  rust: rustIcon,
  go: goIcon,
  java: javaIcon,
  shell: shellIcon,
  "c++": cppIcon,
  "c#": csharpIcon,
};

function requireDesktopRuntime() {
  if (!isTauri()) {
    throw new Error(
      "当前只启动了前端预览，无法调用 MCP 市场后端。请从桌面启动 Aier 后重试。",
    );
  }
}

const iconRequests = createMarketRequests();
const pendingIcons = new Set<() => void>();
let runningIcons = 0;
async function loadVisibleIcon(identifier: string, signal: AbortSignal) {
  if (runningIcons >= 2) {
    if (pendingIcons.size >= 40) return null;
    await new Promise<void>((resolve) => {
      const wake = () => {
        pendingIcons.delete(wake);
        signal.removeEventListener("abort", wake);
        resolve();
      };
      pendingIcons.add(wake);
      signal.addEventListener("abort", wake, { once: true });
    });
  }
  if (signal.aborted) return null;
  runningIcons++;
  try {
    return await iconRequests.run(signal, (owner) => commands.marketIcon(owner, identifier));
  } finally {
    runningIcons--;
    pendingIcons.values().next().value?.();
  }
}

function MarketIcon({ item, size = 44 }: { item: McpMarketItem; size?: number }) {
  const active = useWorkspaceVisible();
  const iconUrl = safeMarketUrl(item.icon);
  const element = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    if (!active || !element.current || !iconUrl) return;
    const observer = new IntersectionObserver(([entry]) => setVisible(!!entry?.isIntersecting));
    observer.observe(element.current);
    return () => observer.disconnect();
  }, [active, iconUrl]);
  const image = useQuery({
    queryKey: ["market-icon", iconUrl],
    queryFn: ({ signal }) => loadVisibleIcon(item.identifier, signal),
    enabled: active && !!iconUrl && visible, retry: false, gcTime: 0, staleTime: Infinity,
  });
  return (
    <span ref={element} className="mcp-market__service-icon" style={{ width: size, height: size }}>
      {image.data ? <img alt="" width={size} height={size} src={image.data} decoding="async" /> : <AiEntityIcon
        icon={null}
        fallbackBrand={serviceBrand(item.name, true)}
        kind="provider"
        size={size}
      />}
    </span>
  );
}

function ServiceTypeIcon({ type }: { type: string | null | undefined }) {
  const normalized = normalizeMarketServiceType(type);
  const Icon = normalized === "local" ? Laptop : normalized === "remote" ? Cloud : Waypoints;
  return normalized ? (
    <Icon className={`mcp-market__type-icon mcp-market__type-icon--${normalized}`} size={13} aria-hidden="true" />
  ) : null;
}

function MarketCard({ installed, item, onOpen }: {
  installed: boolean;
  item: McpMarketItem;
  onOpen: () => void;
}) {
  const updatedAt = formatMarketDate(item.updatedAt);
  const installs = formatMarketCount(item.installCount);
  const stars = formatMarketCount(item.github?.stars);
  const serviceType = marketServiceTypeLabel(item.connectionType);
  const language = item.github?.language?.trim();
  const languageIcon = language ? marketLanguageIcons[language.toLowerCase()] : undefined;
  const repositoryUrl = safeMarketUrl(item.github?.url);
  const capabilities = [
    { label: "工具", count: item.toolsCount, icon: Hammer },
    { label: "上下文资源", count: item.resourcesCount, icon: Files },
    { label: "提示词", count: item.promptsCount, icon: MessageSquareQuote },
  ].filter(({ count }) => count != null && count > 0);

  return (
    <Card className="mcp-market__card" bodyStyle={{ padding: 0 }}>
      <button
        className="mcp-market__card-button"
        type="button"
        aria-label={`查看 ${item.name} 详情`}
        onClick={onOpen}
      >
        <span className="mcp-market__card-main">
          <span className={`mcp-market__card-heading${language || repositoryUrl ? " mcp-market__card-heading--with-links" : ""}`}>
            <MarketIcon item={item} />
            <span className="mcp-market__card-identity">
              <strong title={item.name}>{item.name}</strong>
              {item.author ? (
                <span title={item.author}>{item.author}</span>
              ) : (
                <code title={item.identifier}>ID · {item.identifier}</code>
              )}
            </span>
          </span>
          <span className="mcp-market__badges">
            {installed && (
              <span className="mcp-market__installed">
                <Check size={13} aria-hidden="true" />
                已安装
              </span>
            )}
            {item.isValidated !== null && (
              <span className={item.isValidated ? "is-validated" : undefined}>
                <BadgeCheck size={13} aria-hidden="true" />
                {item.isValidated ? "已验证" : "未验证"}
              </span>
            )}
            {capabilities.length > 0 && (
              <span className="mcp-market__capability-counts">
                {capabilities.map(({ label, count, icon: CountIcon }) => (
                  <span key={label} title={`${label}：${count}`} aria-label={`${label}：${count}`}>
                    <CountIcon size={13} aria-hidden="true" />
                    {formatMarketCount(count)}
                  </span>
                ))}
              </span>
            )}
          </span>
          <span className="mcp-market__description" title={item.description}>
            <span>{item.description || "暂无描述"}</span>
          </span>
          <span className="mcp-market__card-context">
            {updatedAt && (
              <span>
                <Clock3 size={13} aria-hidden="true" />
                {updatedAt}
              </span>
            )}
            <span>{marketCategoryLabel(item.category)}</span>
          </span>
        </span>
        <span className="mcp-market__card-footer">
          {serviceType ? (
            <span>
              <ServiceTypeIcon type={item.connectionType} />
              {serviceType}服务
            </span>
          ) : (
            <span />
          )}
          <span className="mcp-market__card-stats">
            {installs && (
              <span title={`${item.installCount?.toLocaleString()} 次安装`}>
                <Download size={13} aria-hidden="true" />
                {installs}
              </span>
            )}
            {stars && (
              <span title={`${item.github?.stars?.toLocaleString()} GitHub Stars`}>
                <Star size={13} aria-hidden="true" />
                {stars}
              </span>
            )}
          </span>
        </span>
      </button>
      {(language || repositoryUrl) && (
        <div className="mcp-market__card-links">
          {language && (
            <span className="mcp-market__language-icon" title={`编程语言：${language}`} role="img" aria-label={`编程语言：${language}`}>
              {languageIcon ? <Icon icon={languageIcon} width={20} height={20} aria-hidden="true" /> : <Code2 size={20} aria-hidden="true" />}
            </span>
          )}
          {repositoryUrl && (
            <a href={repositoryUrl} title={repositoryUrl} aria-label={`打开 ${item.name} 的 Git 仓库`}
              onClick={(event) => {
                event.preventDefault();
                void commandData(commands.openMcpMarketRepository(repositoryUrl)).catch((error: unknown) => {
                  toast.error("无法打开 GitHub 仓库", { description: errorMessage(error) });
                });
              }}>
              <McpRepositoryIcon />
            </a>
          )}
        </div>
      )}
    </Card>
  );
}

function MarketDetailTabPanel({
  value,
  children,
}: {
  value: string;
  children: ReactNode;
}) {
  return (
    <Tabs.Content className="mcp-market-detail__tab-content" value={value}>
      <ScrollArea.Root className="mcp-market-detail__tab-scroll">
        <ScrollArea.Viewport className="mcp-market-detail__viewport">
          <div className="mcp-market-detail__tab-panel">{children}</div>
        </ScrollArea.Viewport>
        <ScrollArea.Scrollbar orientation="vertical" className="mcp-market__scrollbar">
          <ScrollArea.Thumb className="mcp-market__scroll-thumb" />
        </ScrollArea.Scrollbar>
      </ScrollArea.Root>
    </Tabs.Content>
  );
}

type CapabilityViewMode = "document" | "json";

function MarketCapabilityCollection<T>({
  title,
  description,
  items,
  emptyLabel,
  getKey,
  renderItem,
}: {
  title: string;
  description: string;
  items: readonly T[];
  emptyLabel: string;
  getKey: (item: T) => string;
  renderItem: (item: T) => ReactNode;
}) {
  const [viewMode, setViewMode] = useState<CapabilityViewMode>("document");

  return (
    <section className="mcp-market-detail__capability-section">
      <div className="mcp-market-detail__capability-heading">
        <h3>
          {title}
          <span className="mcp-market-detail__section-count">{items.length}</span>
        </h3>
        <ToggleGroup
          type="single"
          value={viewMode}
          className="mcp-market-detail__view-toggle"
          aria-label={`${title}显示方式`}
          onValueChange={(value) => {
            if (value) setViewMode(value as CapabilityViewMode);
          }}
        >
          <ToggleGroupItem value="document">文档</ToggleGroupItem>
          <ToggleGroupItem value="json">JSON</ToggleGroupItem>
        </ToggleGroup>
      </div>
      <p className="mcp-market-detail__capability-description">{description}</p>
      {viewMode === "json" ? (
        <pre className="mcp-market-detail__json" tabIndex={0} aria-label={`${title} JSON`}>
          <code>{JSON.stringify(items, null, 2)}</code>
        </pre>
      ) : items.length > 0 ? (
        <div className="mcp-market-detail__detail-list">
          {items.map((item) => (
            <div key={getKey(item)}>{renderItem(item)}</div>
          ))}
        </div>
      ) : (
        <div className="empty-panel mcp-market-detail__capability-empty" role="status">
          <Inbox size={36} strokeWidth={1.25} aria-hidden="true" />
          <span>{emptyLabel}</span>
        </div>
      )}
    </section>
  );
}

function MarketCapabilityDisclosure({
  name,
  description,
  children,
}: {
  name: string;
  description: string | null;
  children: ReactNode;
}) {
  return (
    <Collapsible.Root className="mcp-market-detail__disclosure">
      <Collapsible.Trigger className="mcp-market-detail__disclosure-trigger">
        <span>
          <strong>{name}</strong>
          {description && <small>{description}</small>}
        </span>
        <ChevronRight className="mcp-market-detail__disclosure-chevron" size={17} aria-hidden="true" />
      </Collapsible.Trigger>
      <Collapsible.Content className="mcp-market-detail__disclosure-content">
        {children}
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function MarketSkillDetail({ skill }: { skill: McpMarketSkill }) {
  return (
    <MarketCapabilityDisclosure name={skillDisplayName(skill.name)}
      description={skill.description === null ? null : stripUserSkillPrefix(skill.description)}>
      {skill.inputSchema !== null ? (
        <div className="mcp-market-detail__schema">
          <strong>输入参数 Schema</strong>
          <pre tabIndex={0}><code>{stripUserSkillPrefix(JSON.stringify(skill.inputSchema, null, 2))}</code></pre>
        </div>
      ) : (
        <p className="mcp-market-detail__inline-empty">暂无输入参数 Schema。</p>
      )}
      {skill.outputSchema !== null && (
        <div className="mcp-market-detail__schema">
          <strong>输出结果 Schema</strong>
          <pre tabIndex={0}><code>{stripUserSkillPrefix(JSON.stringify(skill.outputSchema, null, 2))}</code></pre>
        </div>
      )}
    </MarketCapabilityDisclosure>
  );
}

function MarketPromptDetail({ prompt }: { prompt: McpMarketPrompt }) {
  const argumentsList = prompt.arguments ?? [];
  return (
    <MarketCapabilityDisclosure name={prompt.name} description={prompt.description}>
      {argumentsList.length > 0 ? (
        <dl className="mcp-market-detail__argument-list">
          {argumentsList.map((argument) => (
            <div key={argument.name}>
              <dt>
                <code>{argument.name}</code>
                <span>{argument.required ? "必填" : "可选"}</span>
              </dt>
              <dd>{argument.description || "暂无参数说明"}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <p className="mcp-market-detail__inline-empty">此提示词没有参数。</p>
      )}
    </MarketCapabilityDisclosure>
  );
}

function MarketResourceDetail({ resource }: { resource: McpMarketResource }) {
  return (
    <MarketCapabilityDisclosure
      name={resource.name || resource.uri}
      description={resource.description}
    >
      <dl className="mcp-market-detail__resource-detail">
        <div>
          <dt>资源 URI</dt>
          <dd><code>{resource.uri}</code></dd>
        </div>
        <div>
          <dt>MIME 类型</dt>
          <dd>{resource.mimeType || "未提供"}</dd>
        </div>
      </dl>
    </MarketCapabilityDisclosure>
  );
}

function MarketDetailView({
  detail,
  installedPluginId,
  installPanel,
  checking,
  onInstall,
  onManage,
}: {
  detail: McpMarketDetail;
  installedPluginId: string | null;
  installPanel?: ReactNode;
  checking: boolean;
  onInstall: () => void;
  onManage: (pluginId: string) => void;
}) {
  const updatedAt = formatMarketDate(detail.updatedAt);
  const installs = formatMarketCount(detail.installCount);
  const stars = formatMarketCount(detail.github?.stars);
  const serviceType = marketServiceTypeLabel(detail.connectionType);
  const capabilityTotal = detail.tools.length + detail.prompts.length + detail.resources.length;

  return (
    <div className="mcp-market-detail__layout">
      <div className="mcp-market-detail__content">
        <header className="mcp-market-detail__summary">
          <div className="mcp-market-detail__hero">
            <MarketIcon item={detail} size={64} />
            <div className="mcp-market-detail__identity">
              <div className="mcp-market-detail__title-row">
                <Dialog.Title title={detail.name}>{detail.name}</Dialog.Title>
                {detail.isValidated !== null && (
                  <span
                    className={`mcp-market-detail__validation${
                      detail.isValidated ? " is-validated" : ""
                    }`}
                  >
                    <BadgeCheck size={15} aria-hidden="true" />
                    {detail.isValidated ? "已验证" : "未验证"}
                  </span>
                )}
                {detail.toolsCount !== null && (
                  <span
                    className="mcp-market-detail__tool-count"
                    aria-label={`工具：${detail.toolsCount}`}
                  >
                    <Hammer size={15} aria-hidden="true" />
                    {formatMarketCount(detail.toolsCount)}
                  </span>
                )}
              </div>
              <Dialog.Description className="mcp-market-detail__hero-meta">
                {detail.version && <span className="mcp-market-detail__version">{detail.version}</span>}
                <span className="mcp-market-detail__author">
                  {detail.author ?? `ID · ${detail.identifier}`}
                </span>
                {updatedAt && <span>{updatedAt}</span>}
              </Dialog.Description>
            </div>
          </div>

          <div className="mcp-market-detail__facts" aria-label="服务摘要">
            <span className="mcp-market-detail__fact mcp-market-detail__fact--category">
              <Search size={14} aria-hidden="true" />
              {marketCategoryLabel(detail.category)}
            </span>
            {serviceType && (
              <span className="mcp-market-detail__fact">
                <ServiceTypeIcon type={detail.connectionType} />
                {serviceType}服务
              </span>
            )}
            {detail.github?.language && (
              <span className="mcp-market-detail__fact">
                <span className="mcp-market-detail__language-dot" aria-hidden="true" />
                {detail.github.language}
              </span>
            )}
            {detail.github?.license && (
              <span className="mcp-market-detail__fact">
                <Scale size={14} aria-hidden="true" />
                {detail.github.license}
              </span>
            )}
            {installs && (
              <span className="mcp-market-detail__fact" title={`${detail.installCount?.toLocaleString()} 次安装`}>
                <Download size={14} aria-hidden="true" />
                {installs}
              </span>
            )}
            {stars && (
              <span className="mcp-market-detail__fact" title={`${detail.github?.stars?.toLocaleString()} GitHub Stars`}>
                <Star size={14} aria-hidden="true" />
                {stars}
              </span>
            )}
            {detail.ratingAverage !== null && (
              <span className="mcp-market-detail__fact" title="市场评分">
                <Star size={14} aria-hidden="true" />
                {detail.ratingAverage} / 5
              </span>
            )}
          </div>
        </header>

        <Tabs.Root className="mcp-market-detail__tabs" defaultValue="overview">
          <Tabs.List className="mcp-market-detail__tab-list" aria-label="MCP 服务详情内容">
            <Tabs.Trigger className="mcp-market-detail__tab" value="overview">
              <BookOpenText size={15} aria-hidden="true" />
              概览
            </Tabs.Trigger>
            <Tabs.Trigger className="mcp-market-detail__tab" value="capabilities">
              <ListChecks size={15} aria-hidden="true" />
              服务器特性
              {capabilityTotal > 0 && (
                <span className="mcp-market-detail__tab-count">{formatMarketCount(capabilityTotal)}</span>
              )}
            </Tabs.Trigger>
            <Tabs.Trigger className="mcp-market-detail__tab" value="versions">
              <History size={15} aria-hidden="true" />
              版本信息
            </Tabs.Trigger>
          </Tabs.List>

          <MarketDetailPanels detail={detail} />
        </Tabs.Root>
      </div>

      {installPanel ?? (
        <aside className="mcp-market-detail__install" aria-label="安装服务">
          <span className="mcp-market-detail__install-icon">
            <Server size={22} aria-hidden="true" />
          </span>
          <h3>{installedPluginId ? "MCP 服务已安装" : "安装 MCP 服务"}</h3>
          <p>
            {installedPluginId
              ? "可在插件页查看能力、修改连接配置、测试或卸载。"
              : "应用会优先选择可信的远程连接或固定版本安装包，并只要求填写必要参数。"}
          </p>
          <Button
            className="settings-action settings-action--primary"
            disabled={checking}
            onClick={() => installedPluginId ? onManage(installedPluginId) : onInstall()}
          >
            {installedPluginId
              ? <Server size={15} aria-hidden="true" />
              : <Download size={15} aria-hidden="true" />}
            {checking ? "安装状态待确认" : installedPluginId ? "管理插件" : "安装服务"}
          </Button>
        </aside>
      )}
    </div>
  );
}

export function MarketDetailPanels({ detail }: { detail: McpMarketDetail }) {
  return (
    <>
      <MarketDetailTabPanel value="overview">
        <section className="mcp-market-detail__section">
          <h3>服务简介</h3>
          <p className="mcp-market-detail__description">
            {detail.description || "暂无描述"}
          </p>
        </section>
        {(detail.overview?.readme || detail.overview?.summary) ? (
          <section className="mcp-market-detail__overview">
            <h3>服务介绍</h3>
            <MarkdownPreview
              content={detail.overview.readme || detail.overview.summary || ""}
            />
          </section>
        ) : (
          <p className="mcp-market-detail__empty">暂无更多服务介绍。</p>
        )}
      </MarketDetailTabPanel>

      <MarketDetailTabPanel value="capabilities">
        <MarketCapabilityCollection
          title="Skill 列表"
          description="向大语言模型（LLM）暴露的功能接口以执行操作。"
          items={detail.tools}
          emptyLabel="暂无 Skill"
          getKey={(skill) => skill.name}
          renderItem={(skill) => <MarketSkillDetail skill={skill} />}
        />
        <MarketCapabilityCollection
          title="提示词列表"
          description="由用户选择触发的交互式模板。"
          items={detail.prompts}
          emptyLabel="暂无提示词"
          getKey={(prompt) => prompt.name}
          renderItem={(prompt) => <MarketPromptDetail prompt={prompt} />}
        />
        <MarketCapabilityCollection
          title="资源列表"
          description="由客户端附加和管理的上下文数据。"
          items={detail.resources}
          emptyLabel="暂无资源"
          getKey={(resource) => resource.uri}
          renderItem={(resource) => <MarketResourceDetail resource={resource} />}
        />
      </MarketDetailTabPanel>

      <MarketDetailTabPanel value="versions">
        {detail.versions.length > 0 ? (
          <section className="mcp-market-detail__version-history">
            <h3>版本历史</h3>
            <div className="mcp-market-detail__version-table-frame">
              <Table className="mcp-market-detail__version-table">
                <TableHeader>
                  <TableRow>
                    <TableHead>版本</TableHead>
                    <TableHead>通过验证</TableHead>
                    <TableHead>发布时间</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {detail.versions.map((version) => (
                    <TableRow key={version.version}>
                      <TableCell>
                        <span className="mcp-market-detail__version-number">
                          <code>{version.version}</code>
                          {version.isLatest && (
                            <span className="mcp-market-detail__latest-version">最新版本</span>
                          )}
                        </span>
                      </TableCell>
                      <TableCell>
                        <span
                          className={`mcp-market-detail__version-validation${
                            version.isValidated ? " is-validated" : ""
                          }`}
                          aria-label={version.isValidated ? "已通过验证" : "未通过验证"}
                          title={version.isValidated ? "已通过验证" : "未通过验证"}
                        >
                          {version.isValidated ? <Check size={16} aria-hidden="true" /> : "—"}
                        </span>
                      </TableCell>
                      <TableCell>
                        <time dateTime={version.createdAt}>
                          {formatMarketReleaseDate(version.createdAt) ?? "—"}
                        </time>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          </section>
        ) : (
          <p className="mcp-market-detail__empty">暂无版本历史。</p>
        )}
      </MarketDetailTabPanel>
    </>
  );
}

export function McpMarketPage() {
  const path = "/settings/ai/mcp-market";
  const visible = useWorkspaceVisible();
  const navigate = useNavigate();
  const location = useLocation();
  const [fromSkills] = usePageValue(path, "fromSkills", location.state?.fromSkills === true);
  const queryClient = useQueryClient();
  const prefix = marketQueryPrefix;
  const [requests] = useState(createMarketRequests);
  const [draft, setDraft] = useState("");
  const [q, setQ] = useState("");
  const [category, setCategory] = usePageValue<MarketCategoryId>(path, "category", "all");
  const [serviceType, setServiceType] = usePageValue<MarketServiceType>(path, "serviceType", "all");
  const [sort, setSort] = usePageValue<McpMarketSort>(path, "sort", defaultMarketSort);
  const [page, setPage] = usePageValue(path, "page", 1);
  const [pageSize, setPageSize] = usePageValue(path, "pageSize", 20);
  const [identifier, setIdentifier] = usePageValue<string | null>(path, "identifier", null);
  const [installIdentifier, setInstallIdentifier] = useState<string | null>(null);
  useDetachedInstall(installIdentifier !== null);
  const [cancelling, setCancelling] = useState(false);
  const [paused, setPaused] = usePageValue(path, "paused", false);
  const [categoryCountsRequested, setCategoryCountsRequested] = useState(false);
  const [catalogFallback, setCatalogFallback] = useState<{
    categories: string[];
    totalCount: number;
  } | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const columns = 1;
  const [editingSize, setEditingSize] = useState(false);
  useSettingsResidency(path, cancelling ? "pending" :
    editingSize ? "dirty" : "clean");
  useWorkspaceLease(path, draft !== "" || q !== "", "dirty");

  const catalogQuery = useQuery({
    ...queryOptions,
    queryKey: [...prefix, "catalog"],
    enabled: visible && !cancelling && !paused && !catalogFallback && (category !== "all" || q !== ""),
    queryFn: ({ signal }) => {
      requireDesktopRuntime();
      return loadMarketCatalog(requests, signal);
    },
  });
  const rawCategories =
    catalogQuery.data?.categories ?? catalogFallback?.categories ?? [];
  const sourceKey = category === "all" ? null : rawCategories.join("\u0000");
  const pageKey = useCallback(
    (targetPage: number) =>
      [...prefix, "page-v2", category, q, sort, sourceKey, targetPage, pageSize] as const,
    [category, pageSize, prefix, q, sort, sourceKey],
  );
  const loadPage = useCallback(
    (targetPage: number, signal: AbortSignal) => {
      requireDesktopRuntime();
      return loadMappedMarketPage(requests, signal, {
        category,
        q,
        page: targetPage,
        pageSize,
        rawCategories,
        sort,
      });
    },
    [category, pageSize, q, rawCategories, requests, sort],
  );
  const publicPage = page === 1 && pageSize === 20 && category === "all" && !q && sort === defaultMarketSort;
  const cached = useQuery({
    ...queryOptions,
    queryKey: [...prefix, "public-v1"],
    enabled: visible && publicPage && !paused && !cancelling && !queryClient.getQueryData(pageKey(1)),
    queryFn: () => commandData(commands.cachedMarketPage()),
    gcTime: 0, staleTime: Infinity,
  });
  const livePage = useQuery({
    ...queryOptions,
    queryKey: pageKey(page),
    enabled:
      visible && !cancelling && !paused && (category === "all" || rawCategories.length > 0),
    queryFn: ({ signal }) => loadPage(page, signal),
  });
  const fallback = publicPage && !livePage.data ? cached.data : null;
  const pageQuery = {
    ...livePage,
    data: livePage.data ?? fallback?.[0],
    error: fallback ? null : livePage.error,
  };
  useEffect(() => {
    if (category === "all" && q === "" && pageQuery.data) {
      setCatalogFallback({
        categories: pageQuery.data.categories,
        totalCount: pageQuery.data.totalCount,
      });
    }
  }, [category, pageQuery.data, q]);
  const detailQuery = useQuery({
    ...queryOptions,
    queryKey: [...prefix, "detail", identifier],
    enabled: visible && identifier !== null && !cancelling,
    queryFn: ({ signal }) => {
      requireDesktopRuntime();
      if (identifier === null) throw new Error("未选择服务");
      return requests.run(signal, (ownerId) =>
        commands.viewMcpMarketService({ ownerId, identifier }),
      );
    },
  });

  const catalogTotal = catalogQuery.data?.totalCount ?? catalogFallback?.totalCount;
  const categoryCountQuery = useQuery({
    ...queryOptions,
    queryKey: [...prefix, "category-counts-file-v1", rawCategories, catalogTotal],
    staleTime: Infinity,
    enabled:
      visible && categoryCountsRequested &&
      !cancelling &&
      !paused &&
      catalogTotal !== undefined &&
      rawCategories.length > 0,
    queryFn: ({ signal }) => loadMarketCategoryCounts(requests, signal, rawCategories, catalogTotal ?? 0),
  });
  const calculatedCategoryCounts = useMemo(
    () =>
      !categoryCountQuery.data
        ? null
        : aggregateMarketCategoryCounts(categoryCountQuery.data.counts, categoryCountQuery.data.sourceTotalCount),
    [categoryCountQuery.data],
  );
  const categoryCounts = useMemo(() => {
    const counts = calculatedCategoryCounts ?? emptyMarketCategoryCounts();
    if (!calculatedCategoryCounts && catalogTotal !== undefined) {
      counts.all = catalogTotal;
    }
    return counts;
  }, [calculatedCategoryCounts, catalogTotal]);
  const categoryCountsReady = calculatedCategoryCounts !== null;

  const totalCount = pageQuery.data?.totalCount ?? 0;
  const totalPages = pageQuery.data?.totalPages ?? 0;
  const currentPage = pageQuery.data?.currentPage ?? page;
  const sourceItems = pageQuery.data?.items ?? [];
  const items = useMemo(
    () =>
      serviceType === "all"
        ? sourceItems
        : sourceItems.filter(
            (item) => normalizeMarketServiceType(item.connectionType) === serviceType,
          ),
    [serviceType, sourceItems],
  );
  const marketIds = [...new Set(items.map(item => item.identifier))].sort();
  const installations = useQuery({
    ...queryOptions,
    queryKey: ["mcp-plugins", "market-index", marketIds],
    enabled: visible && marketIds.length > 0 && !cancelling,
    gcTime: 0,
    staleTime: 0,
    queryFn: () => commandData(commands.marketInstallations(marketIds)),
  });
  const installedByMarketIdentifier = new Map(Object.entries(installations.data ?? {}));
  const fetching =
    pageQuery.isFetching ||
    (category !== "all" && rawCategories.length === 0 && catalogQuery.isFetching);
  const activeError =
    pageQuery.error ?? (catalogTotal === undefined ? catalogQuery.error : null);
  const error =
    activeError instanceof AiCommandError &&
    activeError.detail.code === "mcp_market.cancelled"
      ? null
      : activeError;
  const controlsDisabled = cancelling;
  const virtualizer = useVirtualizer({
    enabled: visible,
    count: Math.ceil(items.length / columns),
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 112,
    overscan: 2,
  });

  useEffect(() => {
    const current = pageQuery.data;
    if (
      !visible || !current ||
      category !== "all" ||
      categoryCountQuery.isFetching ||
      identifier !== null ||
      paused ||
      cancelling ||
      current.currentPage >= current.totalPages
    ) {
      return;
    }
    const nextPage = current.currentPage + 1;
    void queryClient.prefetchQuery({
      ...queryOptions,
      queryKey: pageKey(nextPage),
      queryFn: ({ signal }) => loadPage(nextPage, signal),
    });
    return () => {
      void queryClient.cancelQueries({
        queryKey: pageKey(nextPage),
        exact: true,
        type: "inactive",
      });
    };
  }, [
    cancelling,
    category,
    categoryCountQuery.isFetching,
    identifier,
    loadPage,
    pageKey,
    pageQuery.data,
    paused,
    visible,
    queryClient,
  ]);
  useEffect(() => retainMarketQueries(queryClient), [queryClient]);
  usePageScroll(path, "marketScrollTop", scrollRef, !!pageQuery.data);
  const listKey = JSON.stringify([category, currentPage, pageSize, q, serviceType, sort]);
  const previousList = useRef(listKey);
  useEffect(() => {
    if (previousList.current === listKey) return;
    previousList.current = listKey;
    scrollRef.current?.scrollTo({ top: 0 });
  }, [listKey]);
  useEffect(
    () => () => {
      void queryClient.cancelQueries({ queryKey: prefix, type: "inactive" });
      void requests.cancelAll().catch(() => undefined);
    },
    [prefix, queryClient, requests],
  );

  const resetPagination = () => {
    setPaused(false);
    setPage(1);
  };
  const search = () => {
    const nextQuery = draft.trim();
    resetPagination();
    setQ(nextQuery);
    if (q === nextQuery && page === 1) void pageQuery.refetch();
  };
  const cancel = async () => {
    setCancelling(true);
    try {
      await requests.cancelAll();
      await queryClient.cancelQueries({ queryKey: prefix });
      setPaused(true);
    } catch (failure) {
      toast.error(errorMessage(failure));
    } finally {
      setCancelling(false);
    }
  };

  return (
    <section className="ai-settings ai-settings--model-pool mcp-market" aria-labelledby="mcp-market-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="mcp-market-heading">MCP 市场</h2>
          <p>从 LobeHub 发现 MCP 服务，按分类、服务类型与真实市场数据筛选。</p>
        </div>
        <Button
          className="settings-action settings-action--quiet"
          disabled={cancelling}
          onClick={() => navigate(fromSkills ? "/settings/ai/plugins?tab=skills" : "/settings/ai/plugins")}
        >
          <ArrowLeft size={15} aria-hidden="true" />
          返回插件
        </Button>
      </header>
      <div className="model-pool-layout">
        <div className="model-pool-results">
          <div className="model-pool-results__toolbar mcp-market__controls">
            <Popover onOpenChange={open => { if (open) setCategoryCountsRequested(true); }}>
              <PopoverTrigger
                className="settings-icon"
                aria-label="MCP 市场筛选"
                data-filtered={category !== "all" || serviceType !== "all"}
              >
                <SlidersHorizontal size={17} />
              </PopoverTrigger>
              <PopoverContent align="start" className="settings-filter-panel mcp-market-filter">
                <ConfigProvider theme={marketSkeletonTheme}>
                  <div className="model-pool-filters__heading">
                    <h3>分类</h3>
                    <span>
                      {categoryCountQuery.isFetching
                        ? "正在统计"
                        : categoryCountQuery.isError
                          ? "统计失败"
                          : "固定分类"}
                    </span>
                  </div>
                  {categoryCountQuery.isError && !categoryCountQuery.isFetching && (
                    <div role="status">
                      <span>{errorMessage(categoryCountQuery.error)}</span>
                      <Button className="settings-action settings-action--quiet" disabled={paused || cancelling}
                        onClick={() => void categoryCountQuery.refetch()}>重试统计</Button>
                    </div>
                  )}
                  <ScrollArea.Root className="mcp-market__category-scroll">
                    <ScrollArea.Viewport className="mcp-market__category-viewport">
                      <ToggleGroup
                        type="single"
                        orientation="vertical"
                        aria-label="MCP 服务分类"
                        className="mcp-market__categories"
                        value={category}
                        disabled={controlsDisabled}
                        onValueChange={(value) => {
                          if (!value) return;
                          resetPagination();
                          setCategory(value as MarketCategoryId);
                        }}
                      >
                        {marketCategories.map(({ id, label, icon: Icon }) => {
                          const count =
                            id === "all" ? catalogTotal : categoryCountsReady ? categoryCounts[id] : undefined;
                          const showSkeleton =
                            count === undefined && (categoryCountQuery.isFetching || fetching) && !error && !paused;
                          return (
                            <ToggleGroupItem key={id} value={id}>
                              <Icon size={16} aria-hidden="true" />
                              <span className="mcp-market__category-label">{label}</span>
                              <span
                                className={`mcp-market__category-count${showSkeleton ? " mcp-market__category-count--loading" : ""}`}
                                aria-busy={showSkeleton}
                              >
                                {showSkeleton ? (
                                  <>
                                    <span className="sr-only">数量加载中</span>
                                    <Skeleton.Input
                                      active
                                      block
                                      size="small"
                                      className="mcp-market__category-count-skeleton"
                                      aria-hidden="true"
                                    />
                                  </>
                                ) : (
                                  (formatMarketCount(count) ?? "—")
                                )}
                              </span>
                            </ToggleGroupItem>
                          );
                        })}
                      </ToggleGroup>
                    </ScrollArea.Viewport>
                    <ScrollArea.Scrollbar orientation="vertical" className="mcp-market__scrollbar">
                      <ScrollArea.Thumb className="mcp-market__scroll-thumb" />
                    </ScrollArea.Scrollbar>
                  </ScrollArea.Root>
                  <div className="mcp-market__type-filter">
                    <h3>服务类型</h3>
                    <ToggleGroup
                      type="single"
                      variant="plain"
                      aria-label="MCP 服务类型"
                      value={serviceType}
                      disabled={controlsDisabled}
                      onValueChange={(value) => {
                        if (!value) return;
                        resetPagination();
                        setServiceType(value as MarketServiceType);
                      }}
                    >
                      {marketServiceTypes.map((option) => (
                        <ToggleGroupItem key={option.value} value={option.value}>
                          {option.label}
                        </ToggleGroupItem>
                      ))}
                    </ToggleGroup>
                  </div>
                </ConfigProvider>
              </PopoverContent>
            </Popover>
            <form
              className="mcp-market__search"
              role="search"
              onSubmit={(event) => {
                event.preventDefault();
                search();
              }}
            >
              <SearchField
                className="model-pool-search"
                aria-label="搜索 MCP 服务"
                placeholder="搜索 MCP 服务"
                maxLength={256}
                value={draft}
                disabled={controlsDisabled}
                onValueChange={setDraft}
              />
              <Button
                className="settings-action settings-action--primary"
                size="small"
                nativeType="submit"
                disabled={controlsDisabled}
              >
                搜索
              </Button>
            </form>
            <div className="mcp-market__control-actions">
              <Select
                value={sort}
                disabled={controlsDisabled}
                onValueChange={(value) => {
                  resetPagination();
                  setSort(value as McpMarketSort);
                }}
              >
                <SelectTrigger className="mcp-market__sort" aria-label="市场排序">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end">
                  {marketSortOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {(fetching || cancelling) && (
                <Button
                  className="settings-action settings-action--quiet"
                  size="small"
                  disabled={cancelling}
                  onClick={() => void cancel()}
                >
                  <Square size={13} aria-hidden="true" />
                  {cancelling ? "正在取消" : "取消"}
                </Button>
              )}
            </div>
          </div>
          <div className="mcp-market__results-scroll" ref={scrollRef} aria-busy={fetching}>
            {fallback && <p role="status">本地目录 · 约 {Math.ceil(fallback[1] / 60)} 分钟前更新
              {livePage.error && <Button className="settings-action" size="small" onClick={() => void livePage.refetch()}>更新失败，重试</Button>}
            </p>}
            {fetching && !error && pageQuery.data === undefined && <MarketCardSkeletons columns={columns} />}
            {error && (
              <div className="settings-state empty-panel" role="alert">
                <p>{errorMessage(error)}</p>
                <Button
                  className="settings-action settings-action--quiet"
                  size="small"
                  disabled={fetching}
                  onClick={() => void (pageQuery.error ? pageQuery.refetch() : catalogQuery.refetch())}
                >
                  重试
                </Button>
              </div>
            )}
            {paused && !fetching && (
              <p className="settings-state" role="status">
                获取已取消，切换分类、提交搜索或选择页码可重新读取。
              </p>
            )}
            {!paused && !fetching && !error && pageQuery.data !== undefined && items.length === 0 && (
              <div className="settings-state empty-panel" role="status">
                <Store size={24} aria-hidden="true" />
                <h3>当前页未找到服务</h3>
                <p>
                  {serviceType === "all"
                    ? "试试其他关键词或分类。"
                    : "当前页没有该服务类型，可切换页码或筛选条件。"}
                </p>
              </div>
            )}
            {!error && items.length > 0 && (
              <div className="mcp-market__virtual-list" style={{ height: virtualizer.getTotalSize() }}>
                {virtualizer.getVirtualItems().map((row) => (
                  <div
                    key={row.key}
                    data-index={row.index}
                    ref={virtualizer.measureElement}
                    className="mcp-market__virtual-row"
                    style={{
                      transform: `translateY(${row.start}px)`,
                      gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                    }}
                  >
                    {items.slice(row.index * columns, (row.index + 1) * columns).map((item) => (
                      <MarketCard
                        installed={installedByMarketIdentifier.has(item.identifier)}
                        key={item.identifier}
                        item={item}
                        onOpen={() => {
                          setIdentifier(item.identifier);
                        }}
                      />
                    ))}
                  </div>
                ))}
              </div>
            )}
          </div>
          <div className="mcp-market__pagination-row">
            <div className="mcp-market__pagination-meta">
              <div className="mcp-market__result-summary" aria-live="polite">
                {serviceType === "all" ? (
                  <>
                    <strong>{formatMarketCount(totalCount)}</strong>
                    <span> 个服务</span>
                  </>
                ) : (
                  <>
                    <strong>{items.length}</strong>
                    <span> 个当前页匹配，共 {formatMarketCount(totalCount)} 个分类结果</span>
                  </>
                )}
              </div>
              <label className="mcp-market__page-size">
                每页
                <InputNumber
                  aria-label="每页服务数量"
                  onFocus={() => setEditingSize(true)}
                  onBlur={() => setEditingSize(false)}
                  min={1}
                  max={marketPageSizeLimit}
                  precision={0}
                  value={pageSize}
                  disabled={controlsDisabled}
                  onChange={(value) => {
                    if (
                      value !== null &&
                      Number.isInteger(value) &&
                      value >= 1 &&
                      value <= marketPageSizeLimit
                    ) {
                      setPageSize(value);
                      setPage(1);
                      setPaused(false);
                    }
                  }}
                />
              </label>
            </div>
            {totalCount > 0 && !error && (
              <nav className="settings-pagination" aria-label="MCP 市场分页">
                <Suspense fallback={null}>
                  <ElementPagination
                    currentPage={currentPage}
                    pageSize={pageSize}
                    pageCount={totalPages}
                    total={totalCount}
                    layout="prev, pager, next, total"
                    onCurrentChange={(next) => {
                      if (!controlsDisabled && next >= 1 && next <= totalPages) {
                        setPage(next);
                        setPaused(false);
                      }
                    }}
                  />
                </Suspense>
              </nav>
            )}
          </div>
        </div>
      </div>

      <Dialog.Root
        open={identifier !== null}
        onOpenChange={(open) => {
          if (!open) {
            setIdentifier(null);
            setInstallIdentifier(null);
          }
        }}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content
            className={`dialog-content mcp-market-detail${installIdentifier ? " is-installing" : ""}`}
          >
            {detailQuery.isFetching && !detailQuery.data && !detailQuery.error && (
              <div className="settings-state" role="status">
                <Dialog.Title className="sr-only">MCP 服务详情</Dialog.Title>
                <Dialog.Description className="sr-only">正在读取所选服务的市场资料。</Dialog.Description>
                <LoaderCircle size={18} className="is-spinning" aria-hidden="true" />
                正在读取详情…
              </div>
            )}
            {detailQuery.error && (
              <div className="mcp-market-detail__error" role="alert">
                <Dialog.Title>MCP 服务详情</Dialog.Title>
                <Dialog.Description>无法读取所选服务的市场资料。</Dialog.Description>
                <p className="settings-notice settings-notice--error">{errorMessage(detailQuery.error)}</p>
                <Button
                  className="settings-action settings-action--quiet"
                  size="small"
                  disabled={detailQuery.isFetching}
                  onClick={() => void detailQuery.refetch()}
                >
                  重试详情
                </Button>
              </div>
            )}
            {detailQuery.data && !detailQuery.error && (
              <MarketDetailView
                detail={detailQuery.data}
                checking={!installations.isSuccess || installations.isFetching || !marketIds.includes(detailQuery.data.identifier)}
                installedPluginId={installedByMarketIdentifier.get(detailQuery.data.identifier) ?? null}
                installPanel={
                  installIdentifier === detailQuery.data.identifier ? (
                    <McpInstallPanel
                      key={detailQuery.data.identifier}
                      identifier={detailQuery.data.identifier}
                      displayName={detailQuery.data.name}
                      onInstalled={(plugin) => {
                        setInstallIdentifier(null);
                        void queryClient.invalidateQueries({ queryKey: ["mcp-plugins"] });
                        navigate(`/settings/ai/plugins?plugin=${encodeURIComponent(plugin.id)}`);
                      }}
                      onManage={(pluginId) => {
                        setInstallIdentifier(null);
                        navigate(`/settings/ai/plugins?plugin=${encodeURIComponent(pluginId)}`);
                      }}
                      onClose={() => setInstallIdentifier(null)}
                    />
                  ) : undefined
                }
                onInstall={() => {
                  setInstallIdentifier(detailQuery.data.identifier);
                }}
                onManage={(pluginId) => navigate(`/settings/ai/plugins?plugin=${encodeURIComponent(pluginId)}`)}
              />
            )}
            <div className="dialog-actions">
              <Dialog.Close asChild>
                <Button className="settings-action settings-action--quiet">关闭</Button>
              </Dialog.Close>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </section>
  );
}
