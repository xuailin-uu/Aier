import {
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { isTauri } from "@tauri-apps/api/core";
import { toast } from "sonner";
import ConfigProvider from "antd/es/config-provider";
import InputNumber from "antd/es/input-number";
import Skeleton from "antd/es/skeleton";
import { Dialog, ScrollArea } from "radix-ui";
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
  BadgeCheck,
  Clock3,
  Cloud,
  Code2,
  Download,
  ExternalLink,
  Files,
  Hammer,
  Laptop,
  LoaderCircle,
  MessageSquareQuote,
  Search,
  Server,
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
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ToggleGroup,
  ToggleGroupItem,
} from "../../components/ui";
import type {
  McpMarketItem_Serialize as McpMarketItem,
  McpMarketSort,
} from "../../lib/ipc/bindings";
import { commands } from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import {
  aggregateMarketCategoryCounts,
  defaultMarketSort,
  emptyMarketCategoryCounts,
  formatMarketCount,
  formatMarketDate,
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
      "当前只启动了前端 Vite 服务，无法调用 MCP 市场后端。请在 Windows CMD 中使用 pnpm tauri:dev 启动完整应用。",
    );
  }
}

function MarketIcon({ item, size = 44 }: { item: McpMarketItem; size?: number }) {
  const iconUrl = safeMarketUrl(item.icon);
  return (
    <span className="mcp-market__service-icon" style={{ width: size, height: size }}>
      <AiEntityIcon
        icon={iconUrl ? { source: "url", value: iconUrl } : null}
        kind="provider"
        size={size}
      />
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

function MarketCard({ item, onOpen }: {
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
              <svg fill="currentColor" width="20" height="20" viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg" aria-hidden="true">
                <path d="M12 0c6.63 0 12 5.276 12 11.79-.001 5.067-3.29 9.567-8.175 11.187-.6.118-.825-.25-.825-.56 0-.398.015-1.665.015-3.242 0-1.105-.375-1.813-.81-2.181 2.67-.295 5.475-1.297 5.475-5.822 0-1.297-.465-2.344-1.23-3.169.12-.295.54-1.503-.12-3.125 0 0-1.005-.324-3.3 1.209a11.32 11.32 0 00-3-.398c-1.02 0-2.04.133-3 .398-2.295-1.518-3.3-1.209-3.3-1.209-.66 1.622-.24 2.83-.12 3.125-.765.825-1.23 1.887-1.23 3.169 0 4.51 2.79 5.527 5.46 5.822-.345.294-.66.81-.765 1.577-.69.31-2.415.81-3.495-.973-.225-.354-.9-1.223-1.845-1.209-1.005.015-.405.56.015.781.51.28 1.095 1.327 1.23 1.666.24.663 1.02 1.93 4.035 1.385 0 .988.015 1.916.015 2.196 0 .31-.225.664-.825.56C3.303 21.374-.003 16.867 0 11.791 0 5.276 5.37 0 12 0z" />
              </svg>
            </a>
          )}
        </div>
      )}
    </Card>
  );
}

export function McpMarketPage() {
  const queryClient = useQueryClient();
  const prefix = marketQueryPrefix;
  const [requests] = useState(createMarketRequests);
  const [draft, setDraft] = useState("");
  const [q, setQ] = useState("");
  const [category, setCategory] = useState<MarketCategoryId>("all");
  const [serviceType, setServiceType] = useState<MarketServiceType>("all");
  const [sort, setSort] = useState<McpMarketSort>(defaultMarketSort);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [identifier, setIdentifier] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [installNotice, setInstallNotice] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [paused, setPaused] = useState(false);
  const [catalogFallback, setCatalogFallback] = useState<{
    categories: string[];
    totalCount: number;
  } | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState(1);

  const catalogQuery = useQuery({
    ...queryOptions,
    queryKey: [...prefix, "catalog"],
    enabled: !cancelling,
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
  const pageQuery = useQuery({
    ...queryOptions,
    queryKey: pageKey(page),
    enabled:
      !cancelling && !paused && (category === "all" || rawCategories.length > 0),
    queryFn: ({ signal }) => loadPage(page, signal),
  });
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
    enabled: identifier !== null && !cancelling,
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
    queryKey: [...prefix, "category-counts-file-v1"],
    staleTime: Infinity,
    enabled:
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
  useEffect(() => {
    if (categoryCountQuery.error && !(categoryCountQuery.error instanceof AiCommandError &&
      categoryCountQuery.error.detail.code === "mcp_market.cancelled")) {
      toast.warning("分类数量缓存不可用", { description: errorMessage(categoryCountQuery.error) });
    }
  }, [categoryCountQuery.error]);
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
    count: Math.ceil(items.length / columns),
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 278,
    overscan: 2,
  });

  useEffect(() => {
    const current = pageQuery.data;
    if (
      !current ||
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
    queryClient,
  ]);
  useEffect(() => retainMarketQueries(queryClient), [queryClient]);
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => {
      const width = entry?.contentRect.width ?? 0;
      setColumns(width >= 840 ? 3 : width >= 540 ? 2 : 1);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [category, currentPage, pageSize, q, serviceType, sort]);
  useEffect(
    () => () => {
      void queryClient.cancelQueries({ queryKey: prefix });
      void requests.cancelAll().catch(() => undefined);
    },
    [prefix, queryClient, requests],
  );

  const resetPagination = () => {
    setPaused(false);
    setPage(1);
    setNotice(null);
  };
  const search = () => {
    const nextQuery = draft.trim();
    resetPagination();
    setQ(nextQuery);
    if (q === nextQuery && page === 1) void pageQuery.refetch();
  };
  const cancel = async () => {
    setCancelling(true);
    setNotice(null);
    try {
      await requests.cancelAll();
      await queryClient.cancelQueries({ queryKey: prefix });
      setPaused(true);
    } catch (failure) {
      setNotice(errorMessage(failure));
    } finally {
      setCancelling(false);
    }
  };

  return (
    <section
      className="ai-settings ai-settings--model-pool mcp-market"
      aria-labelledby="mcp-market-heading"
    >
      <header className="settings-section-heading">
        <div>
          <h2 id="mcp-market-heading">MCP 市场</h2>
          <p>从 LobeHub 发现 MCP 服务，按分类、服务类型与真实市场数据筛选。</p>
        </div>
      </header>
      {notice && (
        <p className="settings-notice settings-notice--error" role="alert">
          {notice}
        </p>
      )}
      <div className="model-pool-layout">
        <ConfigProvider theme={marketSkeletonTheme}>
        <aside className="model-pool-filters" aria-label="MCP 市场筛选">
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
                  const count = id === "all" ? catalogTotal : categoryCountsReady ? categoryCounts[id] : undefined;
                  const showSkeleton = count === undefined && !categoryCountQuery.isError && !error && !paused;
                  return (
                    <ToggleGroupItem key={id} value={id}>
                      <Icon size={16} aria-hidden="true" />
                      <span className="mcp-market__category-label">{label}</span>
                      <span className={`mcp-market__category-count${showSkeleton ? " mcp-market__category-count--loading" : ""}`} aria-busy={showSkeleton}>
                        {showSkeleton ? (
                          <>
                            <span className="sr-only">数量加载中</span>
                            <Skeleton.Input active block size="small" className="mcp-market__category-count-skeleton" aria-hidden="true" />
                          </>
                        ) : formatMarketCount(count) ?? "—"}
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
        </aside>
        </ConfigProvider>
        <div className="model-pool-results">
          <div className="model-pool-results__toolbar mcp-market__controls">
            <form
              className="mcp-market__search"
              role="search"
              onSubmit={(event) => {
                event.preventDefault();
                search();
              }}
            >
              <label className="search-field model-pool-search">
                <Search size={15} aria-hidden="true" />
                <input
                  aria-label="搜索 MCP 服务"
                  placeholder="搜索 MCP 服务"
                  maxLength={256}
                  value={draft}
                  disabled={controlsDisabled}
                  onChange={(event) => setDraft(event.target.value)}
                />
              </label>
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
            {fetching && !error && pageQuery.data === undefined && (
              <MarketCardSkeletons columns={columns} />
            )}
            {error && (
              <div className="settings-state model-pool-results__empty" role="alert">
                <p>{errorMessage(error)}</p>
                <Button
                  className="settings-action settings-action--quiet"
                  size="small"
                  disabled={fetching}
                  onClick={() =>
                    void (pageQuery.error ? pageQuery.refetch() : catalogQuery.refetch())
                  }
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
            {!paused &&
              !fetching &&
              !error &&
              pageQuery.data !== undefined &&
              items.length === 0 && (
                <div className="settings-state model-pool-results__empty" role="status">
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
              <div
                className="mcp-market__virtual-list"
                style={{ height: virtualizer.getTotalSize() }}
              >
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
                    {items
                      .slice(row.index * columns, (row.index + 1) * columns)
                      .map((item) => (
                        <MarketCard
                          key={item.identifier}
                          item={item}
                          onOpen={() => {
                            setInstallNotice(null);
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
                    <span>
                      {" "}个当前页匹配，共 {formatMarketCount(totalCount)} 个分类结果
                    </span>
                  </>
                )}
              </div>
              <label className="mcp-market__page-size">
                每页
                <InputNumber
                  aria-label="每页服务数量"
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
            setInstallNotice(null);
          }
        }}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content className="dialog-content mcp-market-detail">
            {detailQuery.isFetching && !detailQuery.data && !detailQuery.error && (
              <div className="settings-state" role="status">
                <Dialog.Title className="sr-only">MCP 服务详情</Dialog.Title>
                <Dialog.Description className="sr-only">
                  正在读取所选服务的市场资料。
                </Dialog.Description>
                <LoaderCircle size={18} className="is-spinning" aria-hidden="true" />
                正在读取详情…
              </div>
            )}
            {detailQuery.error && (
              <div className="mcp-market-detail__error" role="alert">
                <Dialog.Title>MCP 服务详情</Dialog.Title>
                <Dialog.Description>无法读取所选服务的市场资料。</Dialog.Description>
                <p className="settings-notice settings-notice--error">
                  {errorMessage(detailQuery.error)}
                </p>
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
              <div className="mcp-market-detail__layout">
                <ScrollArea.Root className="mcp-market-detail__scroll">
                  <ScrollArea.Viewport className="mcp-market-detail__viewport">
                    <div className="mcp-market-detail__main">
                      <div className="mcp-market-detail__hero">
                        <MarketIcon item={detailQuery.data} size={56} />
                        <div>
                          <Dialog.Title>{detailQuery.data.name}</Dialog.Title>
                          <Dialog.Description>
                            {detailQuery.data.author ?? `ID · ${detailQuery.data.identifier}`}
                          </Dialog.Description>
                        </div>
                      </div>
                      <p className="mcp-market-detail__description">
                        {detailQuery.data.description || "暂无描述"}
                      </p>
                      <dl className="mcp-market-detail__metadata">
                        <div>
                          <dt>分类</dt>
                          <dd>{marketCategoryLabel(detailQuery.data.category)}</dd>
                        </div>
                        {marketServiceTypeLabel(detailQuery.data.connectionType) && (
                          <div>
                            <dt>服务类型</dt>
                            <dd>{marketServiceTypeLabel(detailQuery.data.connectionType)}服务</dd>
                          </div>
                        )}
                        {detailQuery.data.installCount !== null && (
                          <div>
                            <dt>安装量</dt>
                            <dd>{formatMarketCount(detailQuery.data.installCount)}</dd>
                          </div>
                        )}
                        {detailQuery.data.ratingAverage !== null && (
                          <div>
                            <dt>市场评分</dt>
                            <dd>{detailQuery.data.ratingAverage} / 5</dd>
                          </div>
                        )}
                        {detailQuery.data.isValidated !== null && (
                          <div>
                            <dt>验证状态</dt>
                            <dd>{detailQuery.data.isValidated ? "已验证" : "未验证"}</dd>
                          </div>
                        )}
                        {detailQuery.data.github?.stars !== null &&
                          detailQuery.data.github?.stars !== undefined && (
                            <div>
                              <dt>GitHub Star</dt>
                              <dd>{formatMarketCount(detailQuery.data.github.stars)}</dd>
                            </div>
                          )}
                        {detailQuery.data.github?.language && (
                          <div>
                            <dt>主要语言</dt>
                            <dd>{detailQuery.data.github.language}</dd>
                          </div>
                        )}
                        {detailQuery.data.github?.license && (
                          <div>
                            <dt>许可证</dt>
                            <dd>{detailQuery.data.github.license}</dd>
                          </div>
                        )}
                        {formatMarketDate(detailQuery.data.updatedAt) && (
                          <div>
                            <dt>更新时间</dt>
                            <dd>{formatMarketDate(detailQuery.data.updatedAt)}</dd>
                          </div>
                        )}
                        {detailQuery.data.version && (
                          <div>
                            <dt>版本</dt>
                            <dd>{detailQuery.data.version}</dd>
                          </div>
                        )}
                      </dl>
                      {(safeMarketUrl(detailQuery.data.github?.url) ||
                        safeMarketUrl(detailQuery.data.homepage)) && (
                        <div className="mcp-market-detail__links">
                          {safeMarketUrl(detailQuery.data.github?.url) && (
                            <a
                              href={safeMarketUrl(detailQuery.data.github?.url) ?? undefined}
                              target="_blank"
                              rel="noreferrer noopener"
                            >
                              GitHub
                              <ExternalLink size={12} aria-hidden="true" />
                            </a>
                          )}
                          {safeMarketUrl(detailQuery.data.homepage) &&
                            safeMarketUrl(detailQuery.data.homepage) !==
                              safeMarketUrl(detailQuery.data.github?.url) && (
                              <a
                                href={safeMarketUrl(detailQuery.data.homepage) ?? undefined}
                                target="_blank"
                                rel="noreferrer noopener"
                              >
                                <ExternalLink size={15} aria-hidden="true" />
                                项目主页
                              </a>
                            )}
                        </div>
                      )}
                      {(detailQuery.data.overview?.readme ||
                        detailQuery.data.overview?.summary) && (
                        <div className="mcp-market-detail__overview">
                          <h3>服务介绍</h3>
                          <MarkdownPreview
                            content={
                              detailQuery.data.overview.readme ||
                              detailQuery.data.overview.summary ||
                              ""
                            }
                          />
                        </div>
                      )}
                    </div>
                  </ScrollArea.Viewport>
                  <ScrollArea.Scrollbar orientation="vertical" className="mcp-market__scrollbar">
                    <ScrollArea.Thumb className="mcp-market__scroll-thumb" />
                  </ScrollArea.Scrollbar>
                </ScrollArea.Root>
                <aside className="mcp-market-detail__install" aria-label="安装服务">
                  <span className="mcp-market-detail__install-icon">
                    <Server size={22} aria-hidden="true" />
                  </span>
                  <h3>安装 MCP 服务</h3>
                  <p>安装流程将在后续阶段接入；届时可在服务管理中配置连接参数与凭据。</p>
                  <Button
                    className="settings-action settings-action--primary"
                    onClick={() =>
                      setInstallNotice("安装功能正在接入，当前未修改任何本机配置。")
                    }
                  >
                    <Download size={15} aria-hidden="true" />
                    安装服务
                  </Button>
                  {installNotice && (
                    <p className="mcp-market-detail__install-notice" role="status">
                      {installNotice}
                    </p>
                  )}
                </aside>
              </div>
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
