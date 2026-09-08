import { commands } from "../../lib/ipc/bindings";
import type {
  McpMarketItem_Serialize as McpMarketItem,
  McpMarketPage_Serialize as McpMarketPage,
  McpMarketSort,
} from "../../lib/ipc/bindings";
import type { QueryClient } from "@tanstack/react-query";
import type { MarketRequests } from "./mcp-market-requests";
export { createMarketRequests, type MarketRequests } from "./mcp-market-requests";
import {
  defaultMarketSort,
  mapMarketCategory,
  marketSortOrder,
  type MarketCategoryId,
} from "./mcp-market-config";

// Mirrors the validated Rust market domain limit and the upstream pageSize contract.
export const marketPageSizeLimit = 40;

export const marketQueryOptions = {
  // IPC is local. WebView online status cannot determine Rust/proxy connectivity.
  networkMode: "always",
  retry: false,
  gcTime: 10 * 60_000,
  staleTime: 5 * 60_000,
  refetchOnWindowFocus: false,
  refetchOnReconnect: false,
  retryOnMount: false,
} as const;

export function retainMarketQueries(client: QueryClient): () => void {
  const cache = client.getQueryCache();
  const trim = () => {
    const completed = cache.findAll({ queryKey: ["mcp-market"] })
      // Newly built queries are idle BEFORE their observer attaches. Removing them here
      // detaches successful responses from the cache and starts an endless render/refetch loop.
      .filter((query) => query.getObserversCount() === 0 &&
        query.state.status !== "pending" && query.state.fetchStatus === "idle")
      .sort((a, b) => Math.max(b.state.dataUpdatedAt, b.state.errorUpdatedAt) -
        Math.max(a.state.dataUpdatedAt, a.state.errorUpdatedAt));
    for (const query of completed.slice(8)) cache.remove(query);
  };
  trim();
  return cache.subscribe((event) => {
    if (event.type === "updated" || event.type === "observerRemoved") trim();
  });
}

type MarketPageInput = {
  category: MarketCategoryId;
  q: string;
  page: number;
  pageSize: number;
  rawCategories: readonly string[];
  sort: McpMarketSort;
};

function searchMarket(
  requests: MarketRequests,
  signal: AbortSignal,
  input: {
    category: string | null;
    q: string | null;
    page: number;
    pageSize: number;
    sort: McpMarketSort;
  },
): Promise<McpMarketPage> {
  return requests.run(signal, (ownerId) =>
    commands.searchMcpMarket({
      ownerId,
      category: input.category,
      q: input.q,
      page: input.page,
      pageSize: input.pageSize,
      sort: input.sort,
      order: marketSortOrder,
    }),
  );
}

export function loadMarketCatalog(
  requests: MarketRequests,
  signal: AbortSignal,
): Promise<McpMarketPage> {
  return searchMarket(requests, signal, {
    category: null,
    q: null,
    page: 1,
    pageSize: 1,
    sort: defaultMarketSort,
  });
}

/** The backend reads its versioned file first and only fills a missing/corrupt cache. */
export function loadMarketCategoryCounts(
  requests: MarketRequests,
  signal: AbortSignal,
  categories: readonly string[],
  sourceTotalCount: number,
) {
  return requests.run(signal, (ownerId) => commands.getMcpMarketCategoryCounts({
    ownerId,
    sourceTotalCount,
    categories: [...new Set(categories.filter(Boolean))],
  }));
}

async function mapWithConcurrency<T, R>(
  values: readonly T[],
  concurrency: number,
  action: (value: T) => Promise<R>,
): Promise<R[]> {
  const results = new Array<R>(values.length);
  let nextIndex = 0;
  const worker = async () => {
    while (nextIndex < values.length) {
      const index = nextIndex++;
      const value = values[index];
      if (value !== undefined) results[index] = await action(value);
    }
  };
  await Promise.all(
    Array.from({ length: Math.min(concurrency, values.length) }, worker),
  );
  return results;
}

function sortValue(item: McpMarketItem, sort: McpMarketSort): number | null {
  if (sort === "installCount") return item.installCount;
  if (sort === "isValidated") return item.isValidated === null ? null : item.isValidated ? 1 : 0;
  if (sort === "stars") return item.github?.stars ?? null;
  if (!item.updatedAt) return null;
  const timestamp = Date.parse(item.updatedAt);
  return Number.isNaN(timestamp) ? null : timestamp;
}

function compareMarketItems(
  left: McpMarketItem,
  right: McpMarketItem,
  sort: McpMarketSort,
): number {
  const leftValue = sortValue(left, sort);
  const rightValue = sortValue(right, sort);
  if (leftValue === null && rightValue !== null) return 1;
  if (leftValue !== null && rightValue === null) return -1;
  if (leftValue !== null && rightValue !== null && leftValue !== rightValue) {
    return rightValue - leftValue;
  }
  const installDifference = (right.installCount ?? -1) - (left.installCount ?? -1);
  if (installDifference !== 0) return installDifference;
  return left.identifier.localeCompare(right.identifier, "en");
}

type CategoryCursor = {
  category: string;
  items: McpMarketItem[];
  index: number;
  nextPage: number;
  totalPages: number;
  totalCount: number;
};

async function loadCategoryCursor(
  requests: MarketRequests,
  signal: AbortSignal,
  category: string,
  q: string,
  sort: McpMarketSort,
): Promise<CategoryCursor> {
  const first = await searchMarket(requests, signal, {
    category,
    q: q || null,
    page: 1,
    pageSize: marketPageSizeLimit,
    sort,
  });
  return {
    category,
    items: first.items,
    index: 0,
    nextPage: 2,
    totalPages: first.totalPages,
    totalCount: first.totalCount,
  };
}

async function refillCategoryCursor(
  requests: MarketRequests,
  signal: AbortSignal,
  cursor: CategoryCursor,
  q: string,
  sort: McpMarketSort,
): Promise<void> {
  if (cursor.index < cursor.items.length || cursor.nextPage > cursor.totalPages) return;
  const next = await searchMarket(requests, signal, {
    category: cursor.category,
    q: q || null,
    page: cursor.nextPage,
    pageSize: marketPageSizeLimit,
    sort,
  });
  cursor.items = next.items;
  cursor.index = 0;
  cursor.nextPage += 1;
}

/**
 * The upstream API only accepts one raw category. A fixed Chinese category can own
 * several raw values, so read the required sorted prefix from each source and merge it.
 */
export async function loadMappedMarketPage(
  requests: MarketRequests,
  signal: AbortSignal,
  input: MarketPageInput,
): Promise<McpMarketPage> {
  if (input.category === "all") {
    return searchMarket(requests, signal, {
      category: null,
      q: input.q || null,
      page: input.page,
      pageSize: input.pageSize,
      sort: input.sort,
    });
  }

  const sourceCategories = [...new Set(input.rawCategories)].filter(
    (category) => mapMarketCategory(category) === input.category,
  );
  if (sourceCategories.length === 0) {
    return {
      items: [],
      categories: [...input.rawCategories],
      currentPage: input.page,
      totalPages: 0,
      totalCount: 0,
      pageSize: input.pageSize,
    };
  }

  const requiredItems = input.page * input.pageSize;
  if (!Number.isSafeInteger(requiredItems) || requiredItems > 200_000) {
    throw new Error("固定分类最多浏览前 200,000 条排序结果，请增加搜索关键词后重试。");
  }
  const deadline = new AbortController();
  const abort = () => deadline.abort();
  signal.addEventListener("abort", abort, { once: true });
  if (signal.aborted) abort();
  let timedOut = false;
  const timer = window.setTimeout(() => {
    timedOut = true;
    abort();
  }, 60_000);
  let totalCount = 0;
  const mergedItems: McpMarketItem[] = [];
  try {
    const cursors = await mapWithConcurrency(sourceCategories, 2, (sourceCategory) =>
      loadCategoryCursor(requests, deadline.signal, sourceCategory, input.q, input.sort),
    );
    totalCount = cursors.reduce((total, cursor) => total + cursor.totalCount, 0);
    const identifiers = new Set<string>();
    while (mergedItems.length < requiredItems) {
      const exhausted = cursors.filter(
        (cursor) =>
          cursor.index >= cursor.items.length && cursor.nextPage <= cursor.totalPages,
      );
      await mapWithConcurrency(exhausted, 2, (cursor) =>
        refillCategoryCursor(
          requests,
          deadline.signal,
          cursor,
          input.q,
          input.sort,
        ),
      );

      let best: CategoryCursor | null = null;
      for (const cursor of cursors) {
        const candidate = cursor.items[cursor.index];
        if (!candidate) continue;
        const current = best ? best.items[best.index] : undefined;
        if (!current || compareMarketItems(candidate, current, input.sort) < 0) {
          best = cursor;
        }
      }
      if (!best) break;
      const candidate = best.items[best.index];
      best.index += 1;
      if (candidate && !identifiers.has(candidate.identifier)) {
        identifiers.add(candidate.identifier);
        mergedItems.push(candidate);
      }
    }
  } catch (failure) {
    if (timedOut && !signal.aborted) {
      throw new Error("固定分类聚合超过 60 秒，已停止读取，请缩小关键词后重试。");
    }
    throw failure;
  } finally {
    window.clearTimeout(timer);
    signal.removeEventListener("abort", abort);
  }
  const start = (input.page - 1) * input.pageSize;
  const items = mergedItems.slice(start, start + input.pageSize);

  return {
    items,
    categories: [...input.rawCategories],
    currentPage: input.page,
    totalPages: totalCount === 0 ? 0 : Math.ceil(totalCount / input.pageSize),
    totalCount,
    pageSize: input.pageSize,
  };
}
