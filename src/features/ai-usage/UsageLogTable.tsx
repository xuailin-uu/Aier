import { ArrowDown, ArrowUp, ArrowUpDown, Check, ChevronDown } from "lucide-react";
import { useState } from "react";

import {
  ModelSelector, ModelSelectorContent, ModelSelectorEmpty, ModelSelectorInput,
  ModelSelectorItem, ModelSelectorList, ModelSelectorName, ModelSelectorTrigger,
} from "../../components/ai-elements/model-selector";

import { AiEntityIcon, AiIconName, AiSettingsPagination } from "../ai-settings";
import { SearchField } from "../../components/ui/SearchField";
import {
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
} from "../../components/ui";
import {
  formatDateTime,
  formatLatencyMs,
  formatTokenCount,
  latencyTone,
  outcomeLabel,
  sourceLabel,
  statusTone,
  type AiUsageAnalyticsResponse,
  type AiUsageLogItem,
  type AiUsageLogQuery,
} from "./analytics-data";

type UsageLogTableProps = {
  items: AiUsageLogItem[];
  total: number;
  loading: boolean;
  error: string | undefined;
  query: AiUsageLogQuery;
  models: string[];
  shares: AiUsageAnalyticsResponse["modelShares"];
  onSelectorChange?: (open: boolean) => void;
  onQueryChange: (patch: Partial<AiUsageLogQuery>) => void;
  onSelectDetail: (item: AiUsageLogItem) => void;
};

export function UsageLogTable({
  items,
  total,
  loading,
  error,
  query,
  models,
  shares,
  onQueryChange,
  onSelectorChange,
  onSelectDetail,
}: UsageLogTableProps) {
  const [pickerOpen, setOpen] = useState(false);
  const setPickerOpen = (open: boolean) => {
    onSelectorChange?.(open);
    setOpen(open);
  };
  const modelInfo = new Map(shares.map((model) => [model.modelName, model]));
  const selectedModel = query.model ? modelInfo.get(query.model) : undefined;
  const selectModel = (model: string | null) => {
    setPickerOpen(false);
    onQueryChange({ model, page: 1 });
  };
  const sortBy = query.sortBy ?? "createdAt";
  const sortDir = query.sortDir ?? "desc";

  const toggleSort = (field: NonNullable<AiUsageLogQuery["sortBy"]>) => {
    if (sortBy === field) {
      onQueryChange({ sortDir: sortDir === "desc" ? "asc" : "desc", page: 1 });
    } else {
      onQueryChange({ sortBy: field, sortDir: "desc", page: 1 });
    }
  };

  const sortIcon = (field: NonNullable<AiUsageLogQuery["sortBy"]>) => {
    if (sortBy !== field) return <ArrowUpDown size={13} aria-hidden="true" />;
    return sortDir === "asc"
      ? <ArrowUp size={13} aria-hidden="true" />
      : <ArrowDown size={13} aria-hidden="true" />;
  };

  return (
    <section className="usage-log-section" aria-label="调用记录表">
      <div className="usage-log-toolbar">
        <div className="usage-log-toolbar__heading">
          <h3>调用记录</h3>
          {!error && !loading && <span className="usage-count-badge">{total.toLocaleString()} 条</span>}
        </div>
        <div className="usage-log-toolbar__filters">
          <SearchField
            className="usage-log-search" type="search"
            aria-label="搜索调用记录"
            placeholder="搜索模型、端点、请求 ID…"
            value={query.search ?? ""}
            onValueChange={value => onQueryChange({ search: value || null, page: 1 })}
          />
          <ModelSelector open={pickerOpen} onOpenChange={setPickerOpen}>
            <ModelSelectorTrigger className="agent-model-trigger usage-filter-select" aria-label="按模型筛选">
              {query.model && (
                <AiEntityIcon icon={selectedModel?.modelIcon} kind="model" modelId={selectedModel?.modelId ?? query.model} />
              )}
              <span>{query.model ?? "全部模型"}</span>
              <ChevronDown size={14} aria-hidden="true" />
            </ModelSelectorTrigger>
            <ModelSelectorContent title="按模型筛选" className="agent-model-picker" initialModelId={query.model}>
              <ModelSelectorInput placeholder="搜索历史调用模型" />
              <ModelSelectorList aria-label="历史调用模型">
                <ModelSelectorEmpty>没有匹配的调用模型</ModelSelectorEmpty>
                {[...new Set([...models, query.model])].map((name) => {
                  if (!name) return null;
                  const info = modelInfo.get(name);
                  return (
                    <ModelSelectorItem key={name} value={name} onSelect={() => selectModel(name)}>
                      <AiEntityIcon icon={info?.modelIcon} kind="model" modelId={info?.modelId ?? name} />
                      <ModelSelectorName>{name}</ModelSelectorName>
                      {query.model === name && <Check size={16} aria-label="已选择" />}
                    </ModelSelectorItem>
                  );
                })}
              </ModelSelectorList>
              <div className="agent-model-picker__footer">
                <button type="button" aria-pressed={!query.model} onClick={() => selectModel(null)}>全部模型</button>
              </div>
            </ModelSelectorContent>
          </ModelSelector>
          <Select
            value={query.statusClass ?? "__all__"}
            onValueChange={(value) => onQueryChange({ statusClass: value === "__all__" ? null : value, page: 1 })}
          >
            <SelectTrigger className="usage-filter-select" aria-label="按状态码筛选">
              <SelectValue placeholder="全部状态码" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__all__">全部状态码</SelectItem>
              <SelectItem value="200">200 成功</SelectItem>
              <SelectItem value="429">429 限流</SelectItem>
              <SelectItem value="2xx">2xx 成功</SelectItem>
              <SelectItem value="4xx">4xx 客户端/限流</SelectItem>
              <SelectItem value="5xx">5xx 服务端</SelectItem>
              <SelectItem value="unknown">未记录状态码</SelectItem>
            </SelectContent>
          </Select>
          <Select
            value={query.outcome ?? "__all__"}
            onValueChange={(value) => onQueryChange({ outcome: value === "__all__" ? null : value, page: 1 })}
          >
            <SelectTrigger className="usage-filter-select" aria-label="按结果筛选">
              <SelectValue placeholder="全部结果" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__all__">全部结果</SelectItem>
              <SelectItem value="completed">成功</SelectItem>
              <SelectItem value="failed">失败</SelectItem>
              <SelectItem value="cancelled">已取消</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>

      <div className="usage-log-table-wrap">
        <Table className="usage-log-table">
          <TableHeader>
            <TableRow>
              <TableHead>
                <button type="button" className="usage-sort-btn" onClick={() => toggleSort("modelName")}>
                  模型 {sortIcon("modelName")}
                </button>
              </TableHead>
              <TableHead>来源 / 端点</TableHead>
              <TableHead>类型</TableHead>
              <TableHead>状态码</TableHead>
              <TableHead>
                <button type="button" className="usage-sort-btn" onClick={() => toggleSort("totalTokens")}>
                  Token {sortIcon("totalTokens")}
                </button>
              </TableHead>
              <TableHead>
                <button type="button" className="usage-sort-btn" onClick={() => toggleSort("totalDurationMs")}>
                  延迟 {sortIcon("totalDurationMs")}
                </button>
              </TableHead>
              <TableHead>响应体</TableHead>
              <TableHead>
                <button type="button" className="usage-sort-btn" onClick={() => toggleSort("createdAt")}>
                  时间 {sortIcon("createdAt")}
                </button>
              </TableHead>
              <TableHead className="usage-col-action">操作</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {error ? (
              <TableRow>
                <TableCell colSpan={9} className="usage-table-empty"><span role="alert">读取调用记录失败：{error}</span></TableCell>
              </TableRow>
            ) : loading ? (
              <TableRow>
                <TableCell colSpan={9} className="usage-table-empty">正在读取调用记录…</TableCell>
              </TableRow>
            ) : items.length === 0 ? (
              <TableRow>
                <TableCell colSpan={9} className="usage-table-empty">当前筛选条件下暂无记录</TableCell>
              </TableRow>
            ) : (
              items.map((item) => {
                const sTone = statusTone(item.statusCode);
                const lTone = latencyTone(item.firstTokenMs ?? item.totalDurationMs);
                return (
                  <TableRow key={`${item.isLegacy ? "m" : "l"}-${item.id}`}>
                    <TableCell>
                      <div className="usage-cell-model">
                        <AiIconName icon={item.modelIcon} kind="model" modelId={item.modelId ?? item.modelName}>
                          <strong>{item.modelName}</strong>
                        </AiIconName>
                        <small>{item.providerName || "—"}</small>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="usage-cell-endpoint">
                        <span title={item.inboundEndpoint ?? undefined}>入站: {item.inboundEndpoint ?? "—"}</span>
                        <span title={item.upstreamEndpoint ?? undefined}>上游: {item.upstreamEndpoint ?? "—"}</span>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="usage-cell-badges">
                        <span className="usage-pill" data-tone={item.source === "agent" ? "primary" : "neutral"}>
                          {sourceLabel(item.source)}
                        </span>
                        <span className="usage-pill" data-tone="neutral">
                          {item.isStream ? "流式" : "非流式"}
                        </span>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="usage-cell-status">
                        <span className="usage-status-badge" data-tone={sTone}>
                          {item.statusCode ?? "—"}
                        </span>
                        <small data-outcome={item.outcome}>{outcomeLabel(item.outcome)}</small>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="usage-cell-tokens">
                        <span className="is-in">↓ {formatTokenCount(item.inputTokens)}</span>
                        <span className="is-out">↑ {formatTokenCount(item.outputTokens)}</span>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="usage-cell-latency" data-tone={lTone}>
                        <span className="usage-cell-latency__bar" aria-hidden="true" />
                        <div>
                          <span>首字 <em>{formatLatencyMs(item.firstTokenMs)}</em></span>
                          <span>总耗时 <em>{formatLatencyMs(item.totalDurationMs)}</em></span>
                          <span>TPS <em>{item.outputTps !== null ? `${item.outputTps.toFixed(1)} tok/s` : "—"}</em></span>
                        </div>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="usage-cell-response" title={item.responsePreview ?? undefined}>
                        {item.responsePreview ?? "—"}
                      </div>
                    </TableCell>
                    <TableCell>
                      <span className="usage-cell-time">{formatDateTime(item.createdAt)}</span>
                    </TableCell>
                    <TableCell className="usage-col-action">
                      <button
                        type="button"
                        className="usage-detail-link"
                        onClick={() => onSelectDetail(item)}
                      >
                        详情
                      </button>
                    </TableCell>
                  </TableRow>
                );
              })
            )}
          </TableBody>
        </Table>
      </div>

      <AiSettingsPagination
        ariaLabel="调用记录分页"
        currentPage={query.page ?? 1}
        pageSize={query.pageSize ?? 20}
        total={total}
        onCurrentPageChange={(page) => onQueryChange({ page })}
      />
    </section>
  );
}
