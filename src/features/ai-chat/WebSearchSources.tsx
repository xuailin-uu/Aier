import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { ExternalLink, Globe2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import type { AiChatMessage } from "../../lib/ipc/bindings";
import { AgentActivityIcon } from "./AgentActivityIcon";

import {
  ReplyLink,
  readLinkPreview,
  Source,
  Sources,
  SourcesContent,
  SourcesTrigger,
} from "../../components/ai-elements";
import type {
  AiChatWebSearch,
  AiChatWebSearchResult,
  WebSearchProviderKind,
} from "../../lib/ipc/bindings";

const providerLabels: Record<WebSearchProviderKind, string> = {
  tavily: "Tavily",
  serpApi: "SerpApi",
  exa: "Exa",
  duckDuckGo: "DuckDuckGo",
};

function sourceHost(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./u, "");
  } catch {
    return url;
  }
}

function sourceDate(value: string | null): string | null {
  if (!value) return null;
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return new Intl.DateTimeFormat("zh-CN", { dateStyle: "medium" }).format(date);
}

function extractionLabel(result: AiChatWebSearchResult): string {
  if (!result.includedInSummary) return "搜索结果";
  switch (result.parseStatus) {
    case "success":
      return "Firecrawl 正文";
    case "failed":
      return "摘要兜底";
    case "notRequested":
      return "搜索摘要";
  }
}

export function WebSearchSources({ search }: { search: AiChatWebSearch }) {
  usePrefetchSourceIcons(search.status === "completed" ? search.results.map(result => result.url) : []);
  if (search.status === "searching") {
    return (
      <div className="ai-chat-web-search-state" role="status">
        <AgentActivityIcon name="web-search" playing />
        正在并发搜索网页并提取正文…
      </div>
    );
  }
  if (search.status === "failed") {
    return (
      <div className="ai-chat-web-search-state ai-chat-web-search-state--fallback" role="status">
        <AgentActivityIcon name="web-search" />
        联网搜索暂不可用，已使用原问题继续生成普通回复
      </div>
    );
  }

  return (
    <Sources className="ai-chat-web-search">
      <SourcesTrigger count={search.results.length} icon={<AgentActivityIcon name="web-search" />} />
      <SourcesContent className="web-source-list">
        {search.results.map((result) => {
          const publishedAt = sourceDate(result.publishedAt);
          return (
            <ReplyLink href={result.url} source={result} key={`${result.index}:${result.url}`}>
              <Source href={result.url}>
                <span className="ai-chat-web-source__index">[{result.index}]</span>
                <SourceIcon url={result.url} size={12} />
                <span className="ai-chat-web-source__body">
                  <strong>{stripUserSkillPrefix(result.title)}</strong>
                  <span className="ai-chat-web-source__meta">
                    {sourceHost(result.url)} · {providerLabels[result.provider]}
                    {publishedAt ? ` · ${publishedAt}` : ""} · {extractionLabel(result)}
                  </span>
                  {result.snippet && <span className="ai-chat-web-source__snippet">{stripUserSkillPrefix(result.snippet)}</span>}
                </span>
              </Source>
            </ReplyLink>
          );
        })}
      </SourcesContent>
    </Sources>
  );
}

export type Citation = { index: number; url: string; title: string; snippet: string };

export function messageSources(message: Pick<AiChatMessage, "webSearch" | "toolCalls">): Citation[] {
  if (message.webSearch) return message.webSearch.results.filter(row => row.includedInSummary);
  const sources = new Map<string, Citation>();
  for (const call of message.toolCalls) {
    if (call.status !== "completed" || !call.output || !["web_search", "search_web"].includes(call.name)) continue;
    try {
      const rows: unknown = JSON.parse(call.output);
      if (!Array.isArray(rows)) continue;
      for (const row of rows) {
        if (typeof row?.url !== "string" || !/^https?:\/\//iu.test(row.url) || sources.has(row.url)) continue;
        sources.set(row.url, { index: sources.size + 1, url: row.url,
          title: typeof row.title === "string" ? row.title : sourceHost(row.url),
          snippet: typeof row.snippet === "string" ? row.snippet : "" });
      }
    } catch { /* Unstructured tool output cannot supply reliable citation targets. */ }
  }
  return [...sources.values()];
}

const SOURCE_ICON_CACHE_LIMIT = 200;
const SOURCE_ICON_MISS_TTL_MS = 30_000;
const sourceIconCache = new Map<string, { value: string | null; expiresAt: number }>();
const inFlightSourceIcons = new Map<string, Promise<string | null>>();

function normalizeSourceOrigin(url: string): string {
  if (!URL.canParse(url)) return "";
  const origin = new URL(url).origin;
  return /^https?:/u.test(origin) ? origin : "";
}

function readCachedSourceIcon(origin: string): string | null | undefined {
  const entry = sourceIconCache.get(origin);
  if (!entry) return undefined;
  if (entry.expiresAt < Date.now()) {
    sourceIconCache.delete(origin);
    return undefined;
  }
  return entry.value;
}

export function rememberSourceIcon(url: string, value: string | null) {
  const origin = normalizeSourceOrigin(url);
  if (!origin) return;
  if (value === null && readCachedSourceIcon(origin)) return;
  if (sourceIconCache.has(origin)) sourceIconCache.delete(origin);
  sourceIconCache.set(origin, {
    value,
    expiresAt: value ? Number.POSITIVE_INFINITY : Date.now() + SOURCE_ICON_MISS_TTL_MS,
  });
  while (sourceIconCache.size > SOURCE_ICON_CACHE_LIMIT) {
    const oldest = sourceIconCache.keys().next().value;
    if (oldest === undefined) break;
    sourceIconCache.delete(oldest);
  }
}

async function loadPreviewIcon(targetUrl: string): Promise<string | null> {
  const controller = new AbortController();
  const preview = await readLinkPreview(targetUrl, controller.signal);
  return preview.iconDataUrl ?? null;
}

// Fire all unique site icon requests concurrently and deduplicate by origin.
export function fetchSourceIcon(origin: string, fallbackUrl?: string): Promise<string | null> {
  if (!origin || !isTauri()) return Promise.resolve(null);
  const cached = readCachedSourceIcon(origin);
  if (cached !== undefined) return Promise.resolve(cached);
  const existing = inFlightSourceIcons.get(origin);
  if (existing) return existing;

  const candidates = [origin + "/"];
  if (fallbackUrl && fallbackUrl !== origin + "/" && normalizeSourceOrigin(fallbackUrl) === origin) {
    candidates.push(fallbackUrl);
  }

  const promise = (async () => {
    for (const target of candidates) {
      try {
        const icon = await loadPreviewIcon(target);
        if (icon) {
          rememberSourceIcon(origin, icon);
          return icon;
        }
      } catch {
        // Fall back to the article URL when the site root fails or rejects preview.
      }
    }
    rememberSourceIcon(origin, null);
    return null;
  })().finally(() => {
    inFlightSourceIcons.delete(origin);
  });

  inFlightSourceIcons.set(origin, promise);
  return promise;
}

export function usePrefetchSourceIcons(urls: readonly string[]) {
  const queryClient = useQueryClient();
  const originMap = new Map<string, string>();
  for (const url of urls) {
    const origin = normalizeSourceOrigin(url);
    if (origin && !originMap.has(origin)) originMap.set(origin, url);
  }
  const originKey = [...originMap.keys()].sort().join("\n");

  useEffect(() => {
    if (!isTauri() || !originKey) return;
    let active = true;
    const tasks = originKey.split("\n").map(origin => {
      const sampleUrl = originMap.get(origin);
      const cached = readCachedSourceIcon(origin);
      if (cached !== undefined) {
        queryClient.setQueryData(["ai", "source-icon", origin], cached);
        return Promise.resolve();
      }
      if (!active) return Promise.resolve();
      return queryClient.prefetchQuery({
        queryKey: ["ai", "source-icon", origin],
        queryFn: () => fetchSourceIcon(origin, sampleUrl),
        staleTime: Infinity,
        gcTime: 30 * 60_000,
      });
    });
    void Promise.allSettled(tasks);
    return () => { active = false; };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [originKey, queryClient]);
}

export function SourceIcon({ url, size = 16 }: { url: string; size?: number }) {
  const [failed, setFailed] = useState(false);
  const origin = normalizeSourceOrigin(url);
  const { data } = useQuery({
    queryKey: ["ai", "source-icon", origin],
    queryFn: () => fetchSourceIcon(origin, url),
    initialData: () => readCachedSourceIcon(origin),
    enabled: isTauri() && !!origin,
    retry: false,
    staleTime: 5 * 60_000,
    gcTime: 30 * 60_000,
    refetchOnWindowFocus: false,
  });
  return data && !failed
    ? <img src={data} alt="" width={size} height={size} onError={() => setFailed(true)} />
    : <Globe2 size={size} aria-hidden="true" />;
}

function sidebarSourceText(source: Omit<Citation, "index">) {
  const url = URL.canParse(source.url) ? new URL(source.url) : null;
  const address = stripUserSkillPrefix(source.url.trim());
  const host = url?.hostname.replace(/^www\./u, "") || address;
  const site = url && !url.username && !url.password && /^https?:$/u.test(url.protocol) ? address : host;

  function distinctText(value: string) {
    const text = stripUserSkillPrefix(value).trim();
    if (!text || text === address || text === host) return "";
    if (!url) return text;

    const bare = text.replace(/^www\./iu, "");
    const domain = url.host.replace(/^www\./u, "");
    if (bare.replace(/\/$/u, "").toLowerCase() === domain) return "";
    if (bare === domain + url.pathname + url.search + url.hash) return "";
    if (URL.canParse(text) && new URL(text).href === url.href) return "";
    return text;
  }

  const title = distinctText(source.title);
  const snippet = distinctText(source.snippet);
  return { site: title ? host : site, title, snippet: snippet === title ? "" : snippet };
}

export function WebSourceList({ sources, onOpen, layout = "compact" }: {
  layout?: "compact" | "sidebar";
  sources: readonly Omit<Citation, "index">[];
  onOpen?: ((url: string) => void) | undefined;
}) {
  usePrefetchSourceIcons(useMemo(() => sources.map(source => source.url), [sources]));
  if (layout === "sidebar") {
    return <div className="chat-artifacts__list web-source-list" role="list" aria-label="网页来源列表" data-reply-preview-boundary>
      {sources.map(source => {
        const { site, title, snippet } = sidebarSourceText(source);
        return <div className="chat-artifacts__row" key={source.url} role="listitem">
          <ReplyLink href={source.url} source={source} label={title}>
            <a className="chat-artifacts__open" href={source.url} target="_blank" rel="noopener noreferrer"
              onClick={onOpen && (event => {
                event.preventDefault();
                onOpen(source.url);
              })}>
              <span className="web-source__site">
                <SourceIcon url={source.url} />
                <bdi>{site}</bdi>
              </span>
              {title && <span className="web-source__title" dir="auto">{title}</span>}
              {snippet && <span className="web-source__snippet" dir="auto">{snippet}</span>}
            </a>
          </ReplyLink>
        </div>;
      })}
    </div>;
  }
  return <div className="chat-artifacts__list web-source-list" role="list" aria-label="网页来源列表">
    {sources.map(source => (
      <div className="chat-artifacts__row" key={source.url} role="listitem">
        <a className="chat-artifacts__open" href={source.url} target="_blank" rel="noopener noreferrer"
          title={stripUserSkillPrefix(source.url)} onClick={onOpen && (event => {
            event.preventDefault();
            onOpen(source.url);
          })}>
          <span className="web-source__icon" aria-hidden="true">
            <SourceIcon url={source.url} size={14} />
          </span>
          <span className="chat-artifacts__name">
            {stripUserSkillPrefix(source.title || sourceHost(source.url))}
            <small>{sourceHost(source.url)}{source.snippet ? ` · ${stripUserSkillPrefix(source.snippet)}` : ""}</small>
          </span>
          <ExternalLink size={14} aria-hidden="true" />
        </a>
      </div>
    ))}
  </div>;
}

export function WebSearchCitationLinks({ message, onOpen }: {
  message: AiChatMessage;
  onOpen: (sources: readonly Citation[]) => void;
}) {
  const citations = messageSources(message);
  if (!citations.length) return null;
  const sites = [...new Map(citations.map(row => [sourceHost(row.url), row.url])).values()];
  return (
    <button type="button" className="ai-chat-source-pill" aria-label={"查看 " + citations.length + " 条来源"}
      onClick={() => onOpen(citations)}>
      {sites.slice(0, 4).map(url => <SourceIcon key={url} url={url} />)}
      <span>+{citations.length}</span>
    </button>
  );
}
