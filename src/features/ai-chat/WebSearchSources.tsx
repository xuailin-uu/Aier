import { ReplyContextMenu, type ReplyContextActions } from "./ReplyContextMenu";
import { useQuery } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { Globe2 } from "lucide-react";
import { useState } from "react";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui";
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
      <SourcesContent>
        {search.results.map((result) => {
          const publishedAt = sourceDate(result.publishedAt);
          return (
            <ReplyLink href={result.url} source={result} key={`${result.index}:${result.url}`}>
              <Source href={result.url}>
                <span className="ai-chat-web-source__index">[{result.index}]</span>
                <span className="ai-chat-web-source__body">
                  <strong>{result.title}</strong>
                  <span className="ai-chat-web-source__meta">
                    {sourceHost(result.url)} · {providerLabels[result.provider]}
                    {publishedAt ? ` · ${publishedAt}` : ""} · {extractionLabel(result)}
                  </span>
                  {result.snippet && <span className="ai-chat-web-source__snippet">{result.snippet}</span>}
                </span>
              </Source>
            </ReplyLink>
          );
        })}
      </SourcesContent>
    </Sources>
  );
}

type Citation = { index: number; url: string; title: string; snippet: string };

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

function SourceIcon({ url }: { url: string }) {
  const [failed, setFailed] = useState(false);
  const origin = URL.canParse(url) ? new URL(url).origin : "";
  const { data } = useQuery({
    queryKey: ["ai", "source-icon", origin],
    queryFn: async ({ signal }) => (await readLinkPreview(origin + "/", signal)).iconDataUrl ?? null,
    enabled: isTauri() && /^https?:/u.test(origin), retry: false, staleTime: 60_000, gcTime: 60_000,
  });
  return data && !failed ? <img src={data} alt="" onError={() => setFailed(true)} /> : <Globe2 aria-hidden />;
}

export function WebSearchCitationLinks({ message, actions }: { message: AiChatMessage; actions?: ReplyContextActions | undefined }) {
  const citations = messageSources(message);
  if (!citations.length) return null;
  const links = <nav>
        {citations.map(result => (
          <ReplyLink href={result.url} source={result} key={result.index}>
            <a href={result.url} target="_blank" rel="noopener noreferrer">
              [{result.index}] {result.title || sourceHost(result.url)}
              <small>{sourceHost(result.url)}</small>
            </a>
          </ReplyLink>
        ))}
  </nav>;
  const sites = [...new Map(citations.map(row => [sourceHost(row.url), row.url])).values()];
  return (
    <Popover>
      <PopoverTrigger className="ai-chat-source-pill" aria-label={"查看 " + citations.length + " 条来源"}>
        {sites.slice(0, 4).map(url => <SourceIcon key={url} url={url} />)}
        <span>+{citations.length}</span>
      </PopoverTrigger>
      <PopoverContent className="ai-chat-source-panel" aria-label="本条回复引用链接">
        {actions ? <ReplyContextMenu {...actions}>{links}</ReplyContextMenu> : links}
      </PopoverContent>
    </Popover>
  );
}
