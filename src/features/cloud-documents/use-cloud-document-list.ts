import { infiniteQueryOptions, keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useMemo, useRef, type RefObject } from "react";
import type { CloudDocumentPage, CloudListRequest } from "../../lib/ipc/bindings";
import { CloudDocumentError } from "./ipc";
import { listCloudDocuments } from "./list-request";

// Match the native catalog's 10,000-entity limit; metadata only, never editor bodies.
export const CLOUD_LIST_PAGE_SIZE = 100;
export const CLOUD_LIST_MAX_PAGES = 100;
export const CLOUD_LIST_ROW_HEIGHT = 36;
export const CLOUD_LIST_ROW_GAP = 2;
type Scope = "cloud-documents" | "cloud-documents-pinned" | "cloud-documents-home";
type Request = Omit<CloudListRequest, "offset">;
type Options = { enabled?: boolean; version?: number };

export function cloudListQueryOptions(scope: Scope, request: Request, options: Options = {}) {
  return infiniteQueryOptions({
    queryKey: [scope, request, options.version ?? 0],
    initialPageParam: { offset: 0, reveal: true },
    queryFn: ({ pageParam, signal }) => listCloudDocuments({ ...request, offset: pageParam.offset, revealId: pageParam.reveal ? request.revealId ?? null : null }, signal),
    getNextPageParam: (page: CloudDocumentPage) => page.nextOffset == null ? undefined : { offset: page.nextOffset, reveal: false },
    getPreviousPageParam: (page: CloudDocumentPage) => page.offset > 0 ? { offset: Math.max(0, page.offset - CLOUD_LIST_PAGE_SIZE), reveal: false } : undefined,
    maxPages: CLOUD_LIST_MAX_PAGES,
    enabled: options.enabled ?? true,
    placeholderData: keepPreviousData,
    retry: (attempt, error) => error instanceof CloudDocumentError && error.detail.code === "cloud_document.busy" && attempt < 3,
    retryDelay: 250, gcTime: 0, refetchOnWindowFocus: false,
  });
}

export function mergeCloudDocumentPages(pages: readonly CloudDocumentPage[]): CloudDocumentPage | undefined {
  if (!pages.length) return undefined;
  const entries = new Map<string, CloudDocumentPage["entries"][number]>();
  const ancestors: CloudDocumentPage["ancestors"] = {}, paths: CloudDocumentPage["paths"] = {}, activity: CloudDocumentPage["activity"] = {};
  const folders = new Set<string>();
  for (const page of pages) {
    for (const meta of page.entries) {
      entries.set(meta.id, meta);
      ancestors[meta.id] = page.ancestors[meta.id] ?? [];
      paths[meta.id] = page.paths[meta.id] ?? meta.name;
      if (page.activity[meta.id]) activity[meta.id] = page.activity[meta.id]!;
    }
    for (const id of page.foldersWithChildren) folders.add(id);
  }
  return { entries: [...entries.values()], offset: pages[0]!.offset, nextOffset: pages.at(-1)!.nextOffset, ancestors, paths, activity, foldersWithChildren: [...folders].filter(id => entries.has(id)) };
}

export function useCloudDocumentList(scope: Scope, request: Request, options: Options = {}) {
  const settings = cloudListQueryOptions(scope, request, options);
  const query = useInfiniteQuery(settings);
  const data = useMemo(() => mergeCloudDocumentPages(query.data?.pages ?? []), [query.data]);
  return { ...query, data, scopeKey: JSON.stringify(settings.queryKey) };
}

/** Keep the viewport anchored when scrolling back from a reveal result prepends rows. */
export function useCloudListViewport(query: ReturnType<typeof useCloudDocumentList>, scroll: RefObject<HTMLElement | null>, lastIndex: number | undefined, rowStep: number, enabled = true) {
  const previous = useRef<{ scope: string; offset: number } | null>(null);
  const offset = query.data?.offset ?? 0;
  useLayoutEffect(() => {
    if (query.isPlaceholderData || !query.data) { previous.current = null; return; }
    const element = scroll.current;
    if (element) {
      if (previous.current?.scope === query.scopeKey) element.scrollTop += (previous.current.offset - offset) * rowStep;
      else element.scrollTop = 0;
    }
    previous.current = { scope: query.scopeKey, offset };
  }, [offset, query.scopeKey, query.isPlaceholderData, !!query.data, rowStep, scroll]);
  useEffect(() => {
    if (!enabled || query.isFetching || query.isError || query.isPlaceholderData || !query.data?.entries.length || lastIndex === undefined) return;
    if (query.hasPreviousPage && (scroll.current?.scrollTop ?? Infinity) < rowStep * 4) void query.fetchPreviousPage();
    else if (query.hasNextPage && lastIndex >= query.data.entries.length - 8) void query.fetchNextPage();
  }, [enabled, lastIndex, query.data, query.isFetching, query.isError, query.isPlaceholderData, query.hasPreviousPage, query.hasNextPage, query.fetchPreviousPage, query.fetchNextPage, rowStep, scroll]);
}
