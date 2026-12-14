import { useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { FileSearch, LoaderCircle } from "lucide-react";

import type { FileSearchResponse, FileSearchResult } from "../../lib/ipc/bindings";
import { FileManagerIcon } from "./FileManagerIcon";
import { formatFileSize } from "./model";

const SEARCH_RESULT_ROW_HEIGHT = 44;

type FileSearchResultsProps = {
  wsl?: boolean;
  scoped?: boolean;
  response: FileSearchResponse | null;
  loading: boolean;
  error: string | null;
  onSelect: (result: FileSearchResult) => void;
  onLoadMore: () => void;
  onRetry: () => void;
  onClear: () => void;
};

export function FileSearchResults({
  scoped,
  wsl,
  response,
  loading,
  error,
  onSelect,
  onLoadMore,
  onRetry,
  onClear,
}: FileSearchResultsProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const results = response?.items ?? [];
  const virtualizer = useVirtualizer({
    count: results.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => SEARCH_RESULT_ROW_HEIGHT,
    overscan: 10,
    getItemKey: (index) => results[index]?.displayPath ?? index,
  });

  return (
    <section className="file-search-results" aria-label="文件搜索结果">
      {loading && results.length === 0 ? (
        <div className="file-search-state" role="status">
          <LoaderCircle className="is-spinning" size={18} /> {wsl ? "正在搜索 WSL 发行版…" : scoped ? "正在搜索此文件夹…" : "正在由 Everything 检索…"}
        </div>
      ) : error && results.length === 0 ? (
        <div className="file-search-state file-search-state--error" role="alert">
          <FileSearch size={20} />
          <span>{error}</span>
          <button className="button button--secondary" type="button" onClick={onRetry}>重试搜索</button>
        </div>
      ) : !response ? (
        <div className="file-search-state" role="status">
          <LoaderCircle className="is-spinning" size={18} /> 正在准备检索…
        </div>
      ) : results.length === 0 ? (
        <div className="file-search-state">
          <FileSearch size={24} aria-hidden="true" /><strong>没有匹配项目</strong><span>调整关键词或过滤条件后重试。</span><button className="button button--secondary" type="button" onClick={onClear}>清空搜索</button>
        </div>
      ) : (
        <>
          <div className="file-search-summary">
            <span>{response.partial && "至少 "}{response.totalCount.toLocaleString()} 个结果{response.partial && !response.hasMore && "（部分结果，请缩小范围）"}</span>
            <span>{response?.elapsedMs} ms</span>
          </div>
          <div className="file-search-result-scroll" ref={scrollRef}>
            <div className="file-search-result-list" style={{ height: virtualizer.getTotalSize() }}>
              {virtualizer.getVirtualItems().map((item) => {
                const result = results[item.index];
                if (!result) return null;
                return (
                  <button
                    className="file-search-result"
                    key={result.displayPath}
                    style={{ transform: `translateY(${item.start}px)` }}
                    type="button"
                    title={result.displayPath}
                    onClick={() => onSelect(result)}
                  >
                    <FileManagerIcon entry={result} />
                    <span>
                      <strong>{result.name}</strong>
                      <small>{result.displayPath}</small>
                    </span>
                    <em>{result.isDirectory ? "文件夹" : formatFileSize(result.sizeBytes)}</em>
                  </button>
                );
              })}
            </div>
          </div>
          {error && <div className="file-search-append-error" role="alert"><span>{error}，已加载的结果仍保留。</span><button className="button button--secondary" type="button" disabled={loading} onClick={onRetry}>重试</button></div>}
          {response.hasMore && results.length < 10_240 && (
            <button
              className="file-search-load-more"
              type="button"
              disabled={loading}
              onClick={onLoadMore}
            >
              {loading ? "正在加载…" : "加载更多结果"}
            </button>
          )}
        </>
      )}
    </section>
  );
}
