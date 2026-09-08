import { useCallback, useEffect, useRef, useState, Suspense } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { isTauri } from "@tauri-apps/api/core";
import Input from "antd/es/input";
import InputNumber from "antd/es/input-number";
import { Dialog, ScrollArea } from "radix-ui";
import {
  Eye,
  LoaderCircle,
  Search,
  Square,
  Star,
  Store,
} from "lucide-react";

import { MarkdownPreview } from "../../components/markdown";
import {
  ElementButton as Button,
  ElementCard as Card,
  ElementPagination,
  ToggleGroup,
  ToggleGroupItem,
} from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { AiCommandError, errorMessage } from "./ipc";
import { createMarketRequests, marketQueryOptions as queryOptions, marketPageSizeLimit, retainMarketQueries } from "./mcp-market-query";
import "element-theme-default/lib/icon.css";
import "element-theme-default/lib/pagination.css";
import "./mcp-market.css";

const marketQueryPrefix = ["mcp-market"] as const;

function requireDesktopRuntime() {
  if (!isTauri()) {
    throw new Error(
      "当前只启动了前端 Vite 服务，无法调用 MCP 市场后端。请在 Windows CMD 中使用 pnpm tauri:dev 启动完整应用。",
    );
  }
}

export function McpMarketPage() {
  const queryClient = useQueryClient();
  const prefix = marketQueryPrefix;
  const [requests] = useState(createMarketRequests);
  const [draft, setDraft] = useState("");
  const [q, setQ] = useState("");
  const [category, setCategory] = useState<string | null>(null);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [identifier, setIdentifier] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [paused, setPaused] = useState(false);
  const [categories, setCategories] = useState<string[]>([]);
  const [slowLoading, setSlowLoading] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState(1);

  const pageKey = useCallback((targetPage: number) =>
    [...prefix, "page", category, q, targetPage, pageSize] as const,
    [prefix, category, q, pageSize]);
  const loadPage = useCallback((targetPage: number, signal: AbortSignal) => {
    requireDesktopRuntime();
    return requests.run(signal, (ownerId) =>
      commands.searchMcpMarket({
        ownerId,
        category,
        q: q || null,
        page: targetPage,
        pageSize,
      }),
    );
  }, [requests, category, q, pageSize]);
  const pageQuery = useQuery({
    ...queryOptions,
    queryKey: pageKey(page),
    enabled: !cancelling && !paused,
    queryFn: ({ signal }) => loadPage(page, signal),
  });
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
  const totalCount = pageQuery.data?.totalCount ?? 0;
  const totalPages = pageQuery.data?.totalPages ?? 0;
  const currentPage = pageQuery.data?.currentPage ?? page;
  const items = pageQuery.data?.items ?? [];
  const fetching = pageQuery.isFetching;
  const activeError = pageQuery.error;
  const error =
    activeError instanceof AiCommandError &&
    activeError.detail.code === "mcp_market.cancelled"
      ? null
      : activeError;
  const controlsDisabled = cancelling;
  const virtualizer = useVirtualizer({
    count: Math.ceil(items.length / columns),
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 228,
    overscan: 2,
  });

  useEffect(() => {
    const returned = pageQuery.data?.categories;
    if (returned) setCategories(returned);
  }, [pageQuery.data?.categories]);
  useEffect(() => {
    const current = pageQuery.data;
    if (
      !current ||
      paused ||
      cancelling ||
      current.currentPage >= current.totalPages
    )
      return;
    const nextPage = current.currentPage + 1;
    void queryClient.prefetchQuery({
      ...queryOptions,
      queryKey: pageKey(nextPage),
      queryFn: ({ signal }) => loadPage(nextPage, signal),
    });
    return () => {
      // A speculative page from an old filter must not occupy a foreground request slot.
      // If navigation has made it active, keep the request and reuse its result.
      void queryClient.cancelQueries({
        queryKey: pageKey(nextPage),
        exact: true,
        type: "inactive",
      });
    };
  }, [cancelling, pageQuery.data, paused, queryClient, pageKey, loadPage]);
  useEffect(() => retainMarketQueries(queryClient), [queryClient]);
  useEffect(() => {
    if (!fetching) {
      setSlowLoading(false);
      return;
    }
    const timer = window.setTimeout(() => setSlowLoading(true), 500);
    return () => window.clearTimeout(timer);
  }, [fetching]);
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) =>
      setColumns((entry?.contentRect.width ?? 0) >= 600 ? 2 : 1),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [category, q, currentPage, pageSize]);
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
          <p>从 LobeHub 发现 MCP 服务，按分类和关键词查找连接方式。</p>
        </div>
      </header>
      {notice && (
        <p className="settings-notice settings-notice--error" role="alert">
          {notice}
        </p>
      )}
      <div className="model-pool-layout">
        <aside className="model-pool-filters" aria-label="MCP 市场筛选">
          <div className="model-pool-filters__heading">
            <h3>筛选服务</h3>
            <span>{categories.length} 个分类</span>
          </div>
          <form
            className="mcp-market__search"
            role="search"
            onSubmit={(event) => {
              event.preventDefault();
              search();
            }}
          >
            <Input
              aria-label="搜索 MCP 服务"
              placeholder="搜索名称或关键词"
              prefix={<Search size={14} aria-hidden="true" />}
              maxLength={256}
              value={draft}
              disabled={controlsDisabled}
              onChange={(event) => setDraft(event.target.value)}
            />
            <Button
              className="settings-action settings-action--quiet"
              size="small"
              nativeType="submit"
              disabled={controlsDisabled}
            >
              搜索
            </Button>
          </form>
          <ScrollArea.Root className="mcp-market__category-scroll">
            <ScrollArea.Viewport className="mcp-market__category-viewport">
              <ToggleGroup
                type="single"
                orientation="vertical"
                aria-label="市场实际分类"
                className="mcp-market__categories"
                value={category === null ? "all" : `category:${category}`}
                disabled={controlsDisabled}
                onValueChange={(value) => {
                  if (!value) return;
                  resetPagination();
                  setCategory(value === "all" ? null : value.slice(9));
                }}
              >
                <ToggleGroupItem value="all">全部</ToggleGroupItem>
                {categories.map((value) => (
                  <ToggleGroupItem key={value} value={`category:${value}`}>
                    {value}
                  </ToggleGroupItem>
                ))}
              </ToggleGroup>
            </ScrollArea.Viewport>
            <ScrollArea.Scrollbar
              orientation="vertical"
              className="mcp-market__scrollbar"
            >
              <ScrollArea.Thumb className="mcp-market__scroll-thumb" />
            </ScrollArea.Scrollbar>
          </ScrollArea.Root>
          {categories.length === 0 && fetching && (
            <p className="mcp-market__hint" role="status">
              正在读取分类…
            </p>
          )}
        </aside>
        <div className="model-pool-results">
          <div className="model-pool-results__toolbar">
            <div>
              <strong>{totalCount.toLocaleString()}</strong>
              <span> 个服务</span>
            </div>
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
          <div
            className="mcp-market__results-scroll"
            ref={scrollRef}
            aria-busy={fetching}
          >
            {fetching && pageQuery.data === undefined && (
              <div className="settings-state" role="status">
                <LoaderCircle
                  size={18}
                  className="is-spinning"
                  aria-hidden="true"
                />
                {slowLoading
                  ? "市场网络响应较慢，仍在等待…"
                  : "正在读取市场…"}
              </div>
            )}
            {error && (
              <div
                className="settings-state model-pool-results__empty"
                role="alert"
              >
                <p>{errorMessage(error)}</p>
                <Button
                  className="settings-action settings-action--quiet"
                  size="small"
                  disabled={fetching}
                  onClick={() => void pageQuery.refetch()}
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
              totalCount === 0 && (
                <div
                  className="settings-state model-pool-results__empty"
                  role="status"
                >
                  <Store size={24} aria-hidden="true" />
                  <h3>未找到服务</h3>
                  <p>试试其他关键词或分类。</p>
                </div>
              )}
            {!error && (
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
                        <Card
                          key={item.identifier}
                          className="mcp-market__card"
                        >
                          <div className="mcp-market__card-title">
                            <h3 title={item.name}>{item.name}</h3>
                            <Button
                              className="settings-action settings-action--quiet"
                              size="small"
                              aria-label={`查看 ${item.name} 详情`}
                              onClick={() => setIdentifier(item.identifier)}
                            >
                              <Eye size={14} aria-hidden="true" />
                              详情
                            </Button>
                          </div>
                          <code
                            className="mcp-market__identifier"
                            title={item.identifier}
                          >
                            {item.identifier}
                          </code>
                          <p
                            className="mcp-market__description"
                            title={item.description}
                          >
                            {item.description || "暂无描述"}
                          </p>
                          <div className="mcp-market__metadata">
                            <span title={item.category ?? "未提供分类"}>
                              {item.category ?? "未提供分类"}
                            </span>
                            <span>
                              {item.connectionType ?? "未提供连接类型"}
                            </span>
                          </div>
                          <div className="mcp-market__metadata">
                            <span>
                              <Star size={13} aria-hidden="true" />
                              {item.ratingAverage === null
                                ? "暂无评分"
                                : `${item.ratingAverage} / 5`}
                            </span>
                            <span>
                              安装量{" "}
                              {item.installCount?.toLocaleString() ?? "未提供"}
                            </span>
                          </div>
                        </Card>
                      ))}
                  </div>
                ))}
              </div>
            )}
          </div>
          <div className="mcp-market__pagination-row">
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
                      if (
                        !controlsDisabled &&
                        next >= 1 &&
                        next <= totalPages
                      ) {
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
          if (!open) setIdentifier(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content className="dialog-content mcp-market-detail">
            <Dialog.Title>
              {detailQuery.data?.name ?? "MCP 服务详情"}
            </Dialog.Title>
            <Dialog.Description>
              市场资料仅用于发现服务。实际工具及参数须连接对应 MCP 服务后，通过
              tools/list 获取。
            </Dialog.Description>
            <div className="mcp-market-detail__body">
              <code>{identifier}</code>
              {detailQuery.isFetching && (
                <p className="settings-state" role="status">
                  <LoaderCircle
                    size={18}
                    className="is-spinning"
                    aria-hidden="true"
                  />
                  正在读取详情…
                </p>
              )}
              {detailQuery.error && (
                <div role="alert">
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
                <>
                  <p>{detailQuery.data.description}</p>
                  <dl className="mcp-market-detail__metadata">
                    <dt>分类</dt>
                    <dd>{detailQuery.data.category ?? "未提供"}</dd>
                    <dt>连接类型</dt>
                    <dd>{detailQuery.data.connectionType ?? "未提供"}</dd>
                    <dt>评分</dt>
                    <dd>
                      {detailQuery.data.ratingAverage === null
                        ? "暂无评分"
                        : `${detailQuery.data.ratingAverage} / 5`}
                    </dd>
                    <dt>安装量</dt>
                    <dd>
                      {detailQuery.data.installCount?.toLocaleString() ??
                        "未提供"}
                    </dd>
                    <dt>版本</dt>
                    <dd>{detailQuery.data.version ?? "未提供"}</dd>
                    <dt>项目主页</dt>
                    <dd>{detailQuery.data.homepage ?? "未提供"}</dd>
                  </dl>
                  {detailQuery.data.overview?.readme ||
                  detailQuery.data.overview?.summary ? (
                    <MarkdownPreview
                      content={
                        detailQuery.data.overview.readme ||
                        detailQuery.data.overview.summary ||
                        ""
                      }
                    />
                  ) : null}
                </>
              )}
            </div>
            <div className="dialog-actions">
              <Dialog.Close asChild>
                <Button className="settings-action settings-action--quiet">
                  关闭
                </Button>
              </Dialog.Close>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </section>
  );
}
