import { AlertTriangle } from "lucide-react";
import { Dialog } from "radix-ui";

import { AiIconName } from "../ai-settings/identity";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { CopyButton } from "../../components/ui";
import {
  formatDateTime,
  usageResponseJson,
  formatLatencyMs,
  formatTokenCount,
  outcomeLabel,
  sourceLabel,
  statusTone,
  useAiUsageLogDetail,
  type AiUsageLogItem,
  type UsageLogSelection,
} from "./analytics-data";

type UsageLogDetailModalProps = {
  item: AiUsageLogItem | UsageLogSelection | null;
  onClose: () => void;
};

export function UsageLogDetailModal({ item, onClose }: UsageLogDetailModalProps) {
  const detailQuery = useAiUsageLogDetail(item);
  const detail = detailQuery.data;
  const active = detail?.item ?? (item && "modelName" in item ? item : null);
  const diagnostic = detail && !detail.responseBody?.trim();
  const payload = detail ? usageResponseJson(detail) : "";

  const status = detailQuery.isError ? (
    <div className="usage-env-banner is-error" role="alert">
      读取调用详情失败：{detailQuery.error.message}
      <button type="button" className="usage-detail-link" onClick={() => void detailQuery.refetch()}>重试</button>
    </div>
  ) : detailQuery.isPending ? (
    <div className="usage-payload-empty">正在读取响应体…</div>
  ) : null;

  return (
    <Dialog.Root open={Boolean(item)} onOpenChange={(open) => { if (!open) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay usage-log-dialog-overlay" />
        <Dialog.Content className="dialog-content usage-log-dialog">
          <header className="usage-log-dialog__header">
            <div>
              <Dialog.Title>
                调用详情
                {active?.statusCode != null && (
                  <span className="usage-status-badge" data-tone={statusTone(active.statusCode)}>{active.statusCode}</span>
                )}
                {active?.errorCode && <code>{active.errorCode}</code>}
              </Dialog.Title>
              <Dialog.Description>
                {active ? `${active.modelName} · ${formatDateTime(active.createdAt)}` : "请求诊断元数据与响应体"}
              </Dialog.Description>
            </div>
            <DialogCloseButton aria-label="关闭调用详情" />
          </header>

          {!active && status}
          {active && (
            <div className="usage-log-dialog__body">
              {active.isLegacy && (
                <div className="usage-legacy-notice" role="status">
                  历史消息未保存 HTTP 响应体、状态码和首字延迟。执行状态取自消息记录。
                </div>
              )}

              <div className="usage-meta-grid">
                <MetaCell label="请求 ID" value={active.requestId ?? "—"} mono />
                <MetaCell label="时间" value={formatDateTime(active.createdAt)} />
                <MetaCell label="来源" value={sourceLabel(active.source)} />
                <MetaCell label="结果" value={outcomeLabel(active.outcome)} />
                <MetaCell label="供应商" value={active.providerName || "—"} />
                <MetaCell label="模型" value={
                  <AiIconName icon={active.modelIcon} kind="model" modelId={active.modelId ?? active.modelName}>
                    {active.modelName}
                  </AiIconName>
                } mono />
                <MetaCell label="Key 标签" value={active.apiKeyLabel ?? "—"} mono />
                <MetaCell label="请求类型" value={active.isStream ? "流式" : "非流式"} />
                <MetaCell label="入站端点" value={active.inboundEndpoint ?? "—"} mono />
                <MetaCell label="上游端点" value={active.upstreamEndpoint ?? "—"} mono />
                <MetaCell
                  label="状态码"
                  value={
                    <span className="usage-status-badge" data-tone={statusTone(active.statusCode)}>
                      {active.statusCode ?? "—"}
                    </span>
                  }
                />
                <MetaCell
                  label="上游状态码"
                  value={
                    <span className="usage-status-badge" data-tone={statusTone(active.upstreamStatusCode)}>
                      {active.upstreamStatusCode ?? "—"}
                    </span>
                  }
                />
                <MetaCell
                  label="Token 消耗"
                  value={`输入 ${formatTokenCount(active.inputTokens)} / 输出 ${formatTokenCount(active.outputTokens)}`}
                />
                <MetaCell
                  label="缓存 Token"
                  value={
                    active.cacheReadTokens !== null || active.cacheCreationTokens !== null
                      ? `读 ${formatTokenCount(active.cacheReadTokens)} / 写 ${formatTokenCount(active.cacheCreationTokens)}`
                      : "—"
                  }
                />
                <MetaCell
                  label="首字 / 总耗时"
                  value={`${formatLatencyMs(active.firstTokenMs)} / ${formatLatencyMs(active.totalDurationMs)}`}
                />
                <MetaCell
                  label="输出速率"
                  value={active.outputTps !== null ? `${active.outputTps.toFixed(1)} tok/s` : "—"}
                />
                <MetaCell label="所属项目 / 分组" value={active.projectName ?? "未分组"} />
                <MetaCell label="关联会话" value={active.conversationTitle ?? active.conversationId ?? "—"} />
              </div>

              {(detail?.failureMessage || active.errorMessage || active.errorCode) && (
                <section className="usage-root-cause" aria-label="错误原因">
                  <div className="usage-root-cause__title">
                    <AlertTriangle size={14} aria-hidden="true" />
                    <span>错误信息 {active.errorCode ? `(${active.errorCode})` : ""}</span>
                  </div>
                  <p>{detail?.failureMessage ?? active.errorMessage ?? "请求执行失败"}</p>
                </section>
              )}

              {detail && detail.toolNames.length > 0 && (
                <section className="usage-payload-section">
                  <div className="usage-payload-section__head">
                    <h4>关联工具调用 ({active.toolCallsCount})</h4>
                  </div>
                  <div className="usage-tool-chips">
                    {detail.toolNames.map((name, index) => (
                      <span key={index} className="usage-pill" data-tone="primary">{name}</span>
                    ))}
                  </div>
                </section>
              )}

              <section className="usage-payload-section">
                <div className="usage-payload-section__head">
                  <h4>
                    {diagnostic ? "执行状态" : "响应体"} · JSON
                    {detail?.responseBody && <em className="usage-mini-tag">脱敏摘要</em>}
                    {!active.isLegacy && active.responseTruncated && <em className="usage-mini-tag">已截断</em>}
                  </h4>
                  {payload && (
                    <CopyButton text={payload} aria-label={diagnostic ? "复制执行状态" : "复制响应体"} />
                  )}
                </div>
                {status ?? (payload ? (
                  <pre className="usage-payload-code">{payload}</pre>
                ) : (
                  <div className="usage-payload-empty">无响应体内容</div>
                ))}
              </section>

              {detail?.messageContent && (
                <section className="usage-payload-section">
                  <div className="usage-payload-section__head">
                    <h4>
                      关联消息内容
                      {active.isLegacy && active.responseTruncated && <em className="usage-mini-tag">已截断</em>}
                    </h4>
                    <CopyButton text={detail.messageContent} aria-label="复制关联消息" />
                  </div>
                  <pre className="usage-payload-code">{detail.messageContent}</pre>
                </section>
              )}
            </div>
          )}

          <footer className="dialog-actions usage-log-dialog__footer">
            <Dialog.Close className="button button--secondary">关闭</Dialog.Close>
          </footer>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function MetaCell({ label, value, mono = false }: { label: string; value: React.ReactNode; mono?: boolean }) {
  return (
    <div className="usage-meta-cell">
      <span className="usage-meta-cell__label">{label}</span>
      <span className={`usage-meta-cell__value${mono ? " is-mono" : ""}`}>{value}</span>
    </div>
  );
}
