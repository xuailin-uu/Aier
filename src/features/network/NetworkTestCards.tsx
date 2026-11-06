import { Gauge, LoaderCircle, Pencil, RefreshCw, Trash2 } from "lucide-react";
import { Tooltip } from "radix-ui";
import { useState } from "react";
import type { SpeedTestSite } from "../../lib/ipc/bindings";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "../../components/ui";
import type { SpeedTestSample } from "./speed-test-series";
import { speedHistoryLimit, speedQuality, speedQualityLabels, speedSampleDescription, speedResultLabel } from "./model";

type TestSite = Pick<SpeedTestSite, "id" | "name" | "url" | "iconUrl">;

export function NetworkTestCards({ sites, results, running, run, onEdit, onRemove }: {
  sites: readonly TestSite[];
  results: ReadonlyMap<string, readonly SpeedTestSample[]>;
  running: ReadonlySet<string>;
  run: (ids: string[]) => void;
  onEdit: (id: string) => void;
  onRemove: (id: string) => void;
}) {
  return (
    <Tooltip.Provider delayDuration={150}>
      <section className="network-speed-list" aria-label="测速站点">
        {sites.map((site) => {
          const history = results.get(site.id) ?? [];
          const completed = history.filter((sample) => sample !== undefined);
          const result = completed.at(-1);
          const isRunning = running.has(site.id);
          return (
            <ContextMenu key={site.id}>
              <ContextMenuTrigger asChild>
                <div className="network-speed-row" tabIndex={0} aria-label={`${site.name}，右键管理测速站点`} data-testing={isRunning}>
                  <OfficialSiteIcon iconUrl={site.iconUrl} label={site.name} />
                  <div className="network-site-main" title={site.url}>
                    <strong>{site.name}</strong>
                    <div className="network-speed-history" aria-label={`${site.name} 已完成 ${completed.length}/8 次测试，由左到右`}>
                      {Array.from({ length: speedHistoryLimit }, (_, index) => {
                        const sample = history[index];
                        const pending = sample === undefined;
                        const description = pending
                          ? `第 ${index + 1} 次：${isRunning && index === completed.length ? "测试中" : "待测试"}`
                          : sample === null ? `第 ${index + 1} 次：测试请求失败，请重试` : speedSampleDescription(sample);
                        const quality = pending ? "pending" : sample === null ? "unavailable" : speedQuality(sample);
                        return (
                          <Tooltip.Root key={index}>
                            <Tooltip.Trigger asChild>
                              <span tabIndex={pending ? -1 : 0} role="img" className={`network-speed-dot is-${quality}`} aria-label={description} />
                            </Tooltip.Trigger>
                            <Tooltip.Portal>
                              <Tooltip.Content className="network-speed-tooltip" sideOffset={4}>{description}</Tooltip.Content>
                            </Tooltip.Portal>
                          </Tooltip.Root>
                        );
                      })}
                    </div>
                  </div>
                  <div className="network-speed-reading">
                    <span className={`network-speed-result${result ? ` is-${speedQuality(result)}` : ""}`} aria-live="polite" title={result ? speedSampleDescription(result) : undefined}>
                      {result === null ? "失败" : result ? speedResultLabel(result) : isRunning ? "测试中…" : "待测试"}
                    </span>
                    <button className="network-icon-button" type="button" aria-label={`测试 ${site.name}`} title={`${site.name}：${completed.length}/8 次，点击重新测速`} disabled={running.size > 0} onClick={() => run([site.id])}>
                      {isRunning ? <LoaderCircle className="is-spinning" size={14} /> : <Gauge size={14} />}
                    </button>
                  </div>
                </div>
              </ContextMenuTrigger>
              <ContextMenuContent>
                <ContextMenuItem variant="destructive" disabled={running.size > 0} onSelect={() => onRemove(site.id)}>
                  <Trash2 size={14} aria-hidden="true" />移除
                </ContextMenuItem>
                <ContextMenuItem disabled={running.size > 0} onSelect={() => run([site.id])}>
                  <RefreshCw size={14} aria-hidden="true" />重新测试
                </ContextMenuItem>
                <ContextMenuItem disabled={running.size > 0} onSelect={() => onEdit(site.id)}>
                  <Pencil size={14} aria-hidden="true" />编辑
                </ContextMenuItem>
              </ContextMenuContent>
            </ContextMenu>
          );
        })}
      </section>
    </Tooltip.Provider>
  );
}

export function NetworkTestLegend() {
  return <div className="network-speed-legend" aria-label="延迟颜色图例">
    {(Object.entries(speedQualityLabels) as [keyof typeof speedQualityLabels, string][]).map(([quality, label]) => (
      <span key={quality} title={quality === "excellent" ? "≤100ms" : quality === "good" ? "101–300ms" : quality === "slow" ? ">300ms" : "4 秒超时；连接失败也以灰色标记"}>
        <i className={`network-speed-dot is-${quality}`} aria-hidden="true" />{label}
      </span>
    ))}
  </div>;
}

function OfficialSiteIcon({
  iconUrl,
  label,
}: {
  iconUrl: string | null | undefined;
  label: string;
}) {
  const [failed, setFailed] = useState(false);
  const fallback = [...label.trim()].slice(0, 2).join("").toUpperCase() || "网";
  return (
    <span className="network-site-icon" aria-label={`${label} 图标`}>
      {iconUrl && !failed
        ? <img src={iconUrl} alt="" referrerPolicy="no-referrer" onError={() => setFailed(true)} />
        : <span className="network-site-icon__fallback">{fallback}</span>}
    </span>
  );
}
