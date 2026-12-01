import { AgentActivityIcon } from "./AgentActivityIcon";

import {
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
            <Source href={result.url} key={`${result.index}:${result.url}`}>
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
          );
        })}
      </SourcesContent>
    </Sources>
  );
}

export function WebSearchCitationLinks({ search }: { search: AiChatWebSearch }) {
  if (search.status !== "completed") return null;
  const citations = search.results.filter((result) => result.includedInSummary);
  if (citations.length === 0) return null;
  return (
    <nav aria-label="本条回复引用链接" className="ai-chat-citation-links">
      <span>引用链接</span>
      {citations.map((result) => (
        <a
          aria-label={`引用 ${result.index}：${result.title}`}
          href={result.url}
          key={`${result.index}:${result.url}`}
          rel="noreferrer noopener"
          target="_blank"
          title={result.title}
        >
          [{result.index}]
        </a>
      ))}
    </nav>
  );
}
