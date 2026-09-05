import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  ArrowDown,
  ArrowUp,
  Check,
  CircleGauge,
  Eye,
  Gauge,
  Globe2,
  KeyRound,
  LoaderCircle,
  MapPin,
  Network,
  Pencil,
  Plus,
  RefreshCw,
  Router,
  ShieldCheck,
  ShieldAlert,
  Trash2,
  Wifi,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { toast } from "sonner";

import { commands } from "../../lib/ipc/bindings";
import type {
  NetworkDetailsSnapshot,
  NetworkLatencyResult,
  NetworkLatencySite,
  NetworkTrafficSnapshot,
  SavedWifiProfile,
  SpeedTestResult,
  SpeedTestSite,
} from "../../lib/ipc/bindings";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
} from "../../components/ui";
import { networkCommandData, networkErrorMessage } from "./ipc";
import {
  adapterAddresses,
  adapterKindLabel,
  adapterStatusLabel,
  appendTrafficPoint,
  formatBitsPerSecond,
  formatBytes,
  formatRate,
  riskScoreLabel,
  speedResultLabel,
  trafficPath,
  trafficPointsForRange,
  trafficTimeLabel,
  trafficVolumeForRange,
  type TrafficPoint,
} from "./model";
import "./network.css";

const snapshotKey = ["network-snapshot"] as const;
const detailsKey = ["network-details"] as const;
const sitesKey = ["network-speed-sites"] as const;
const latencySitesKey = ["network-latency-sites"] as const;
const wifiKey = ["saved-wifi-profiles"] as const;

type NetworkSection = "monitor" | "proxy" | "wifi";

export function NetworkPage() {
  const pageRef = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(false);
  const [section, setSection] = useState<NetworkSection>("monitor");
  const [history, setHistory] = useState<TrafficPoint[]>([]);
  const snapshot = useQuery({
    queryKey: snapshotKey,
    queryFn: () => networkCommandData(commands.getNetworkSnapshot()),
    enabled: visible,
    refetchInterval: visible ? 1_000 : false,
    retry: 1,
  });
  const details = useQuery({
    queryKey: detailsKey,
    queryFn: () => networkCommandData(commands.getNetworkDetails()),
    enabled: visible && section === "proxy",
    staleTime: 60_000,
    retry: 1,
  });

  useEffect(() => {
    const element = pageRef.current;
    if (!element || typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => setVisible(entries.some((entry) => entry.isIntersecting)),
      { threshold: 0.01 },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!snapshot.data) return;
    setHistory((points) =>
      appendTrafficPoint(points, {
        sampledAt: snapshot.data.sampledAt,
        upload: snapshot.data.uploadBytesPerSecond,
        download: snapshot.data.downloadBytesPerSecond,
      }),
    );
  }, [snapshot.data]);

  const refresh = async () => {
    await Promise.all([
      snapshot.refetch(),
      section === "proxy" ? details.refetch() : Promise.resolve(),
    ]);
  };

  return (
    <div className="network-page" ref={pageRef}>
      <header className="network-header">
        <div className="network-heading">
          <h1>网络</h1>
          <button
            className="button button--secondary"
            type="button"
            disabled={snapshot.isFetching || details.isFetching}
            onClick={() => void refresh()}
          >
            <RefreshCw
              className={snapshot.isFetching || details.isFetching ? "is-spinning" : undefined}
              size={14}
              aria-hidden="true"
            />
            刷新
          </button>
        </div>
        <nav className="network-tabs" aria-label="网络功能">
          {(
            [
              ["monitor", Activity, "流量与配置"],
              ["proxy", ShieldCheck, "代理检测"],
              ["wifi", Wifi, "已保存 Wi-Fi"],
            ] as const
          ).map(([id, Icon, label]) => (
            <button
              className={section === id ? "is-active" : undefined}
              type="button"
              aria-current={section === id ? "page" : undefined}
              key={id}
              onClick={() => setSection(id)}
            >
              <Icon size={14} aria-hidden="true" />
              {label}
            </button>
          ))}
        </nav>
      </header>

      <main className="network-content">
        {section === "monitor" && (
          <MonitorPanel
            snapshot={snapshot.data}
            history={history}
            loading={snapshot.isPending && !snapshot.data}
            error={snapshot.isError && !snapshot.data ? networkErrorMessage(snapshot.error) : null}
            onRetry={() => void snapshot.refetch()}
          />
        )}
        {section === "proxy" && (
          <ProxyPanel
            details={details.data}
            loading={details.isPending && !details.data}
            error={details.isError && !details.data ? networkErrorMessage(details.error) : null}
            refreshing={details.isFetching}
            onRefresh={() => void details.refetch()}
          />
        )}
        {section === "wifi" && <WifiPanel />}
      </main>
    </div>
  );
}

function MonitorPanel({
  snapshot,
  history,
  loading,
  error,
  onRetry,
}: {
  snapshot: NetworkTrafficSnapshot | undefined;
  history: readonly TrafficPoint[];
  loading: boolean;
  error: string | null;
  onRetry: () => void;
}) {
  const [range, setRange] = useState<60 | 300 | 600>(60);
  if (loading) {
    return <NetworkState icon={<LoaderCircle className="is-spinning" size={22} />}>正在采集网络状态…</NetworkState>;
  }
  if (error) {
    return (
      <NetworkState icon={<ShieldAlert size={24} />} title="无法读取网络状态">
        <span>{error}</span>
        <button className="button button--primary" type="button" onClick={onRetry}>重试</button>
      </NetworkState>
    );
  }
  if (!snapshot) return null;
  const selectedHistory = trafficPointsForRange(history, range);
  const volume = trafficVolumeForRange(selectedHistory);
  const rangeLabel = range === 60 ? "最近 60 秒" : range === 300 ? "最近 5 分钟" : "最近 10 分钟";

  return (
    <div className="network-monitor">
      <section className="network-metrics" aria-label="实时网络摘要">
        <Metric icon={<ArrowDown />} label="下载速度" value={formatRate(snapshot.downloadBytesPerSecond)} tone="download" />
        <Metric icon={<ArrowUp />} label="上传速度" value={formatRate(snapshot.uploadBytesPerSecond)} tone="upload" />
        <Metric icon={<Activity />} label="活跃连接" value={snapshot.activeConnections.toLocaleString()} />
        <Metric icon={<ArrowDown />} label={`下载量 · ${rangeLabel}`} value={formatBytes(volume.download)} />
        <Metric icon={<ArrowUp />} label={`上传量 · ${rangeLabel}`} value={formatBytes(volume.upload)} />
      </section>

      <section className="network-monitor-grid">
        <TrafficChart points={selectedHistory} range={range} onRangeChange={setRange} />
        <AdapterPanel snapshot={snapshot} />
      </section>

      <SpeedTestPanel />
    </div>
  );
}

function Metric({
  icon,
  label,
  value,
  tone,
}: {
  icon: ReactNode;
  label: string;
  value: string;
  tone?: "download" | "upload";
}) {
  return (
    <div className={`network-metric${tone ? ` network-metric--${tone}` : ""}`}>
      <div className="network-metric__label">{icon}{label}</div>
      <strong>{value}</strong>
    </div>
  );
}

function TrafficChart({
  points,
  range,
  onRangeChange,
}: {
  points: readonly TrafficPoint[];
  range: 60 | 300 | 600;
  onRangeChange: (range: 60 | 300 | 600) => void;
}) {
  const width = 760;
  const height = 176;
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const maximum = Math.max(1, ...points.flatMap((point) => [point.upload, point.download]));
  const downloadPath = trafficPath(points, "download", width, height, maximum);
  const uploadPath = trafficPath(points, "upload", width, height, maximum);

  const safeHoverIndex =
    hoverIndex === null || points.length === 0
      ? null
      : Math.min(hoverIndex, points.length - 1);
  const hover = safeHoverIndex === null ? null : points[safeHoverIndex];
  const hoverFraction =
    safeHoverIndex === null || points.length <= 1
      ? 0
      : safeHoverIndex / (points.length - 1);
  const tooltipLeft = Math.min(88, Math.max(12, hoverFraction * 100));

  const handleMouseMove = (event: MouseEvent<HTMLDivElement>) => {
    if (points.length === 0) return;
    const rect = event.currentTarget.getBoundingClientRect();
    const fraction = Math.min(1, Math.max(0, (event.clientX - rect.left) / Math.max(1, rect.width)));
    setHoverIndex(Math.round(fraction * (points.length - 1)));
  };

  return (
    <div className="network-panel network-chart-panel">
      <div className="network-panel__heading">
        <div>
          <h2>实时流量</h2>
          <p>{range === 60 ? "最近 60 秒" : range === 300 ? "最近 5 分钟" : "最近 10 分钟"}，纵轴峰值 {formatRate(maximum)}</p>
        </div>
        <div className="network-chart-controls">
          <div className="network-range-toggle" aria-label="实时流量时间范围">
            {([
              [60, "60 秒"],
              [300, "5 分钟"],
              [600, "10 分钟"],
            ] as const).map(([value, label]) => (
              <button key={value} type="button" className={range === value ? "is-active" : undefined} onClick={() => onRangeChange(value)}>{label}</button>
            ))}
          </div>
          <div className="network-chart-legend" aria-label="图例">
            <span className="is-download">下载</span>
            <span className="is-upload">上传</span>
          </div>
        </div>
      </div>
      <div className="network-chart">
        <div className="network-chart__yaxis" aria-hidden="true">
          {[0, 0.25, 0.5, 0.75, 1].map((position) => (
            <span key={position} style={{ top: `${position * 100}%` }}>{formatRate(maximum * (1 - position))}</span>
          ))}
        </div>
        <div className="network-chart__plot" onMouseMove={handleMouseMove} onMouseLeave={() => setHoverIndex(null)}>
          <svg viewBox={`0 0 ${width} ${height}`} role="img" aria-label="最近 60 秒上传和下载速度折线图" preserveAspectRatio="none">
            {[0, 0.25, 0.5, 0.75, 1].map((position) => (
              <line key={position} x1="0" x2={width} y1={height * position} y2={height * position} className="network-chart__grid" />
            ))}
            {downloadPath && <path d={downloadPath} className="network-chart__line network-chart__line--download" />}
            {uploadPath && <path d={uploadPath} className="network-chart__line network-chart__line--upload" />}
          </svg>
          {hover && (
            <>
              <span className="network-chart__cursor" style={{ left: `${hoverFraction * 100}%` }} />
              <span className="network-chart__dot is-download" style={{ left: `${hoverFraction * 100}%`, top: `${(1 - Math.min(1, hover.download / maximum)) * 100}%` }} />
              <span className="network-chart__dot is-upload" style={{ left: `${hoverFraction * 100}%`, top: `${(1 - Math.min(1, hover.upload / maximum)) * 100}%` }} />
              <div className="network-chart__tooltip" style={{ left: `${tooltipLeft}%` }}>
                <strong>{trafficTimeLabel(hover.sampledAt)}</strong>
                <span className="is-download">下载 {formatRate(hover.download)}</span>
                <span className="is-upload">上传 {formatRate(hover.upload)}</span>
              </div>
            </>
          )}
          {points.length < 2 && <span className="network-chart__waiting">正在积累流量样本…</span>}
        </div>
        <div className="network-chart__xaxis" aria-hidden="true">
          {points.length > 1 && ([0, 0.5, 1] as const).map((fraction) => {
            const index = Math.round(fraction * (points.length - 1));
            const point = points[index];
            if (!point) return null;
            return (
              <span
                key={fraction}
                className={fraction === 0 ? "is-start" : fraction === 1 ? "is-end" : undefined}
                style={{ left: `${fraction * 100}%` }}
              >
                {trafficTimeLabel(point.sampledAt)}
              </span>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function AdapterPanel({ snapshot }: { snapshot: NetworkTrafficSnapshot }) {
  const adapters = snapshot.adapters.filter(
    (adapter) => adapter.kind === "wifi" || adapter.kind === "ethernet",
  );
  const primaryId = adapters.find((adapter) => adapter.isPrimary)?.id ?? adapters[0]?.id ?? "";
  const [selectedId, setSelectedId] = useState(primaryId);

  useEffect(() => {
    setSelectedId((current) =>
      adapters.some((adapter) => adapter.id === current) ? current : primaryId,
    );
  }, [adapters, primaryId]);

  const selected = adapters.find((adapter) => adapter.id === selectedId) ?? adapters[0];
  const addresses = selected ? adapterAddresses(selected) : { ipv4: [], ipv6: [] };
  const [ipv6Expanded, setIpv6Expanded] = useState(false);
  const visibleIpv6 = ipv6Expanded ? addresses.ipv6 : addresses.ipv6.slice(0, 1);

  return (
    <section className="network-panel network-adapter-panel" aria-label="网络适配器详情">
      <div className="network-panel__heading network-adapter-heading">
        <h2>网络适配器</h2>
        {selected && (
          <Select value={selected.id} onValueChange={setSelectedId}>
            <SelectTrigger className="network-adapter-select" size="sm" aria-label="选择网络适配器">
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="end">
              {adapters.map((adapter) => (
                <SelectItem value={adapter.id} key={adapter.id}>
                  {adapter.name}{adapter.isPrimary ? " · 正在使用" : ""}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      </div>

      {selected ? (
        <>
          <div className="network-adapter-identity">
            <span className="network-adapter-icon">
              {selected.kind === "wifi" ? <Wifi size={17} /> : <Network size={17} />}
            </span>
            <div>
              <strong>{selected.name}</strong>
              <span title={selected.description}>{adapterKindLabel(selected.kind)} · {selected.description}</span>
            </div>
            <span className={`network-status network-status--${selected.status}`}>
              {adapterStatusLabel(selected.status)}
            </span>
            {selected.isPrimary && <span className="network-badge">主要网卡</span>}
          </div>
          <dl className="network-definition-list network-adapter-details">
            <Definition label="IPv4 地址" value={addresses.ipv4.join(" · ") || "—"} mono />
            <Definition
              label="IPv6 地址"
              value={visibleIpv6.join(" · ") || "—"}
              mono
              action={addresses.ipv6.length > 1 ? (
                <button className="network-inline-button" type="button" onClick={() => setIpv6Expanded((expanded) => !expanded)}>
                  {ipv6Expanded ? "收起" : `展开 ${addresses.ipv6.length}`}
                </button>
              ) : undefined}
            />
            <Definition label="默认网关" value={selected.gateways.join(" · ") || "—"} mono />
            <Definition
              label="链接速度"
              value={`接收 ${formatBitsPerSecond(selected.receiveLinkSpeedBps)} · 传输 ${formatBitsPerSecond(selected.transmitLinkSpeedBps)}`}
              mono
            />
            <Definition
              label="实时流量"
              value={`↓ ${formatRate(selected.downloadBytesPerSecond)} · ↑ ${formatRate(selected.uploadBytesPerSecond)}`}
              mono
            />
            <Definition
              label="累计流量"
              value={`↓ ${formatBytes(selected.downloadedBytes)} · ↑ ${formatBytes(selected.uploadedBytes)}`}
              mono
            />
            <Definition
              label="IP 配置"
              value={selected.dhcpEnabled === null ? "未知" : selected.dhcpEnabled ? "DHCP" : "静态配置"}
            />
          </dl>
        </>
      ) : (
        <div className="network-empty">
          <Router size={22} />
          <strong>没有可显示的物理网卡</strong>
          <span>请检查 Wi-Fi 或以太网适配器是否已启用。</span>
        </div>
      )}
    </section>
  );
}

function Definition({
  label,
  value,
  mono = false,
  action,
}: {
  label: string;
  value: string;
  mono?: boolean;
  action?: ReactNode;
}) {
  return (
    <div>
      <dt>{label}</dt>
      <dd className={mono ? "is-mono" : undefined}><span>{value}</span>{action}</dd>
    </div>
  );
}

function ProxyPanel({
  details,
  loading,
  error,
  refreshing,
  onRefresh,
}: {
  details: NetworkDetailsSnapshot | undefined;
  loading: boolean;
  error: string | null;
  refreshing: boolean;
  onRefresh: () => void;
}) {
  const queryClient = useQueryClient();
  const latencySites = useQuery({
    queryKey: latencySitesKey,
    queryFn: () => networkCommandData(commands.listNetworkLatencySites()),
  });
  const [latencyResults, setLatencyResults] = useState<NetworkLatencyResult[]>([]);
  const [testingLatency, setTestingLatency] = useState(false);
  const [testingSiteId, setTestingSiteId] = useState<string | null>(null);
  const [editingLatencySite, setEditingLatencySite] = useState<NetworkLatencySite | "new" | null>(null);
  const [deletingLatencySite, setDeletingLatencySite] = useState<NetworkLatencySite | null>(null);
  const latencyBusy = testingLatency || testingSiteId !== null;

  const runLatencyTests = async (siteId?: string) => {
    if (latencyBusy) return;
    if (siteId) {
      setTestingSiteId(siteId);
    } else {
      setTestingLatency(true);
    }
    try {
      const results = await networkCommandData(commands.runNetworkLatencyTests({ siteId: siteId ?? null }));
      setLatencyResults((previous) => {
        if (!siteId) return results;
        return [...previous.filter((result) => result.id !== siteId), ...results];
      });
    } catch (error) {
      if (!siteId) setLatencyResults([]);
      toast.error("外网延迟检测失败", { description: networkErrorMessage(error) });
    } finally {
      setTestingLatency(false);
      setTestingSiteId(null);
    }
  };

  useEffect(() => {
    void runLatencyTests();
  }, []);

  if (loading) {
    return <NetworkState icon={<LoaderCircle className="is-spinning" size={22} />}>正在检测公网出口与代理配置…</NetworkState>;
  }
  if (error) {
    return (
      <NetworkState icon={<ShieldAlert size={24} />} title="无法读取代理检测信息">
        <span>{error}</span>
        <button className="button button--primary" type="button" onClick={onRefresh}>重试</button>
      </NetworkState>
    );
  }

  const egress = details?.egress;
  const riskScore = egress?.riskScore ?? null;
  const location = [egress?.country, egress?.region, egress?.city].filter(Boolean).join(" · ");
  const networkType = egress?.isResidential === null || egress?.isResidential === undefined
    ? "暂无数据"
    : egress.isResidential ? "住宅网络" : "机房 / 商业网络";
  const resultsById = new Map(latencyResults.map((result) => [result.id, result]));
  const latencyTargets = latencySites.data ?? [];

  return (
    <div className="network-section network-proxy-section">
      <div className="network-section-toolbar">
        <div>
          <h2>代理与公网出口</h2>
          <p>出口与风险数据来自第三方公开服务；风险分越低越纯净，仅供网络诊断参考。</p>
        </div>
        <button className="button button--secondary" type="button" disabled={refreshing} onClick={onRefresh}>
          <RefreshCw className={refreshing ? "is-spinning" : undefined} size={14} />重新检测
        </button>
      </div>

      <section className="network-proxy-metrics" aria-label="公网出口摘要">
        <ProxyMetric icon={<Globe2 />} label="公网出口" value={egress?.address ?? details?.egressMessage ?? "不可用"} mono />
        <ProxyMetric
          icon={<ShieldCheck />}
          label="IP 风险"
          value={riskScore === null ? "暂无数据" : `${riskScore} / 100 · ${riskScoreLabel(riskScore)}`}
          tone={riskScore === null ? undefined : riskScore <= 40 ? "success" : riskScore <= 60 ? "warning" : "danger"}
        />
        <ProxyMetric icon={<Network />} label="网络类型" value={networkType} />
        <ProxyMetric icon={<MapPin />} label="地理位置" value={location || "暂无数据"} />
      </section>

      <section className="network-proxy-grid">
        <div className="network-panel">
          <div className="network-panel__heading">
            <div><h2>出口详情</h2><p>{egress ? `数据源 ${egress.source}` : "未获取到公网出口"}</p></div>
            <Globe2 size={18} aria-hidden="true" />
          </div>
          <dl className="network-definition-list">
            <Definition label="IP 地址" value={egress?.address ?? "—"} mono />
            <Definition label="ASN / 组织" value={[egress?.asn ? `AS${egress.asn}` : null, egress?.organization].filter(Boolean).join(" · ") || "—"} />
            <Definition label="地理位置" value={location || "—"} />
            <Definition label="时区" value={egress?.timezone ?? "—"} mono />
            <Definition label="经纬度" value={egress?.latitude && egress.longitude ? `${egress.latitude}, ${egress.longitude}` : "—"} mono />
            <Definition label="广播属性" value={egress?.isBroadcast === null || egress?.isBroadcast === undefined ? "—" : egress.isBroadcast ? "广播 IP" : "非广播 IP"} />
          </dl>
        </div>

        <div className="network-panel">
          <div className="network-panel__heading">
            <div><h2>系统代理</h2><p>{details?.proxy.source ?? "Windows Internet Settings"}</p></div>
            <ShieldCheck size={18} aria-hidden="true" />
          </div>
          <dl className="network-definition-list">
            <div>
              <dt>代理状态</dt>
              <dd><span className={`network-status ${details?.proxy.enabled ? "is-warning" : "is-success"}`}>{details?.proxy.enabled ? "已启用" : "未启用"}</span></dd>
            </div>
            <Definition label="代理服务器" value={details?.proxy.server ?? "—"} mono />
            <Definition label="自动配置" value={details?.proxy.autoConfigUrl ?? "—"} mono />
            <Definition label="代理例外" value={details?.proxy.bypass ?? "—"} mono />
          </dl>
        </div>
      </section>

      <section className="network-panel network-latency-panel" aria-label="外网延迟检测">
        <div className="network-panel__heading">
          <h2>外网延迟</h2>
          <div className="network-latency-actions">
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button className="button button--secondary" type="button" disabled={latencyBusy}>
                  <Plus size={14} />新增检测
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="min-w-48">
                <DropdownMenuItem onSelect={() => setEditingLatencySite("new")}>
                  <Plus size={14} />新增检测站点
                </DropdownMenuItem>
                {latencyTargets.some((target) => !target.builtIn) && <DropdownMenuSeparator />}
                {latencyTargets.filter((target) => !target.builtIn).map((target) => (
                  <DropdownMenuSub key={target.id}>
                    <DropdownMenuSubTrigger>{target.name}</DropdownMenuSubTrigger>
                    <DropdownMenuSubContent>
                      <DropdownMenuItem onSelect={() => setEditingLatencySite(target)}>
                        <Pencil size={14} />编辑
                      </DropdownMenuItem>
                      <DropdownMenuItem variant="destructive" onSelect={() => setDeletingLatencySite(target)}>
                        <Trash2 size={14} />删除
                      </DropdownMenuItem>
                    </DropdownMenuSubContent>
                  </DropdownMenuSub>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
            <button className="button button--primary" type="button" disabled={latencyBusy || latencyTargets.length === 0} onClick={() => void runLatencyTests()}>
              {testingLatency ? <LoaderCircle className="is-spinning" size={14} /> : <CircleGauge size={14} />}
              {testingLatency ? "检测中" : "开始检测"}
            </button>
          </div>
        </div>
        <div className="network-latency-list">
          {latencyTargets.map((target) => {
            const result = resultsById.get(target.id);
            const rowTesting = testingLatency || testingSiteId === target.id;
            const tone = latencyTone(result, rowTesting);
            return (
              <div className="network-latency-row" key={target.id}>
                <OfficialSiteIcon iconUrl={target.iconUrl} label={target.iconName} />
                <div className="network-latency-main"><strong>{target.name}</strong><code title={target.url}>{target.url}</code></div>
                <span className={`network-latency-result is-${tone}`} title={result?.message ?? undefined}>
                  {rowTesting
                    ? "检测中…"
                    : result?.success
                      ? `${result.latencyMs ?? 0} ms`
                      : result?.message ?? "—"}
                </span>
                <div className="network-row-actions">
                  <button className="button button--ghost" type="button" disabled={latencyBusy} onClick={() => void runLatencyTests(target.id)}><Gauge size={14} />测试</button>
                </div>
              </div>
            );
          })}
          {latencyTargets.length === 0 && <div className="network-empty"><Globe2 size={22} /><strong>没有可用的连通性检测站点</strong><span>新增 HTTPS 公网网址后即可开始 Ping 检测。</span></div>}
        </div>
      </section>
      {editingLatencySite && (
        <LatencySiteDialog
          site={editingLatencySite === "new" ? null : editingLatencySite}
          onOpenChange={(open) => !open && setEditingLatencySite(null)}
          onSaved={(sites) => {
            queryClient.setQueryData(latencySitesKey, sites);
            setEditingLatencySite(null);
          }}
        />
      )}
      <DeleteLatencySiteDialog
        site={deletingLatencySite}
        onOpenChange={(open) => !open && setDeletingLatencySite(null)}
        onDeleted={(sites) => {
          queryClient.setQueryData(latencySitesKey, sites);
          setDeletingLatencySite(null);
        }}
      />
    </div>
  );
}

function latencyTone(result: NetworkLatencyResult | undefined, testing: boolean): "waiting" | "green" | "blue" | "yellow" | "red" {
  if (testing || !result) return "waiting";
  if (!result.success || result.latencyMs === null) return "red";
  if (result.latencyMs <= 300) return "green";
  if (result.latencyMs <= 1000) return "blue";
  return "yellow";
}

function ProxyMetric({
  icon,
  label,
  value,
  mono = false,
  tone,
}: {
  icon: ReactNode;
  label: string;
  value: string;
  mono?: boolean;
  tone?: "success" | "warning" | "danger" | undefined;
}) {
  return (
    <div className={`network-proxy-metric${tone ? ` is-${tone}` : ""}`}>
      <span className="network-proxy-metric__icon">{icon}</span>
      <span>{label}</span>
      <strong className={mono ? "is-mono" : undefined} title={value}>{value}</strong>
    </div>
  );
}

function SpeedTestPanel() {
  const queryClient = useQueryClient();
  const sites = useQuery({
    queryKey: sitesKey,
    queryFn: () => networkCommandData(commands.listNetworkSpeedSites()),
  });
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [concurrency, setConcurrency] = useState(2);
  const [running, setRunning] = useState<Set<string>>(new Set());
  const [results, setResults] = useState<Map<string, SpeedTestResult>>(new Map());
  const [editing, setEditing] = useState<SpeedTestSite | "new" | null>(null);
  const [deleting, setDeleting] = useState<SpeedTestSite | null>(null);

  useEffect(() => {
    if (!sites.data) return;
    setSelected((current) => {
      const available = new Set(sites.data.map((site) => site.id));
      const retained = new Set([...current].filter((id) => available.has(id)));
      if (retained.size > 0) return retained;
      return new Set(sites.data.map((site) => site.id));
    });
  }, [sites.data]);

  const run = async (ids: string[]) => {
    if (ids.length === 0) return;
    setRunning(new Set(ids));
    try {
      const nextResults = await networkCommandData(
        commands.runNetworkSpeedTests({
          siteIds: ids,
          concurrency: Math.min(concurrency, ids.length),
        }),
      );
      setResults((current) => {
        const next = new Map(current);
        nextResults.forEach((result) => next.set(result.siteId, result));
        return next;
      });
    } catch (error) {
      toast.error("测速失败", { description: networkErrorMessage(error) });
    } finally {
      setRunning(new Set());
    }
  };

  const updateSites = (value: SpeedTestSite[]) => {
    queryClient.setQueryData(sitesKey, value);
  };

  if (sites.isPending && !sites.data) {
    return <NetworkState icon={<LoaderCircle className="is-spinning" size={22} />}>正在读取测速站点…</NetworkState>;
  }
  if (sites.isError && !sites.data) {
    return <NetworkState icon={<ShieldAlert size={24} />} title="无法读取测速站点"><span>{networkErrorMessage(sites.error)}</span></NetworkState>;
  }

  return (
    <div className="network-speed-section">
      <div className="network-section-toolbar">
        <h2>网络测速</h2>
        <div className="network-section-actions">
          <div className="network-concurrency" aria-label="并发数">
            <span>并发</span>
            {[1, 2, 3, 4].map((value) => (
              <button
                className={concurrency === value ? "is-active" : undefined}
                type="button"
                aria-pressed={concurrency === value}
                key={value}
                onClick={() => setConcurrency(value)}
              >
                {value}
              </button>
            ))}
          </div>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button className="button button--secondary" type="button">
                <Plus size={14} aria-hidden="true" />新增站点
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="min-w-48">
              <DropdownMenuItem onSelect={() => setEditing("new")}>
                <Plus size={14} />新增测速站点
              </DropdownMenuItem>
              {(sites.data ?? []).some((site) => !site.builtIn) && <DropdownMenuSeparator />}
              {(sites.data ?? []).filter((site) => !site.builtIn).map((site) => (
                <DropdownMenuSub key={site.id}>
                  <DropdownMenuSubTrigger>{site.name}</DropdownMenuSubTrigger>
                  <DropdownMenuSubContent>
                    <DropdownMenuItem onSelect={() => setEditing(site)}>
                      <Pencil size={14} />编辑
                    </DropdownMenuItem>
                    <DropdownMenuItem variant="destructive" onSelect={() => setDeleting(site)}>
                      <Trash2 size={14} />删除
                    </DropdownMenuItem>
                  </DropdownMenuSubContent>
                </DropdownMenuSub>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
          <button
            className="button button--primary"
            type="button"
            disabled={running.size > 0 || selected.size === 0}
            onClick={() => void run([...selected])}
          >
            {running.size > 0 ? <LoaderCircle className="is-spinning" size={14} /> : <CircleGauge size={14} />}
            {running.size > 0 ? `正在测试 ${running.size} 个站点` : `并发测试 (${selected.size})`}
          </button>
        </div>
      </div>

      <section className="network-panel network-speed-list" aria-label="测速站点">
        {(sites.data ?? []).map((site) => {
          const result = results.get(site.id);
          const isRunning = running.has(site.id);
          return (
            <div className="network-speed-row" key={site.id}>
              <label className="network-site-select">
                <input
                  type="checkbox"
                  checked={selected.has(site.id)}
                  disabled={running.size > 0}
                  onChange={(event) => {
                    setSelected((current) => {
                      const next = new Set(current);
                      if (event.target.checked) next.add(site.id);
                      else next.delete(site.id);
                      return next;
                    });
                  }}
                />
                <span className="sr-only">选择 {site.name}</span>
              </label>
              <OfficialSiteIcon iconUrl={site.iconUrl} label={site.name} />
              <div className="network-site-main">
                <div><strong>{site.name}</strong>{site.builtIn && <span className="network-badge">内置</span>}</div>
                <code title={site.url}>{site.url}</code>
              </div>
              <div className={`network-speed-result is-${speedTone(result, isRunning)}`}>
                {isRunning ? (
                  <><LoaderCircle className="is-spinning" size={14} />正在测试…</>
                ) : (
                  <><span>{result?.success ? <Check size={14} /> : <Activity size={14} />}</span>{speedResultLabel(result)}</>
                )}
              </div>
              <div className="network-row-actions">
                <button className="button button--ghost" type="button" disabled={running.size > 0} onClick={() => void run([site.id])}>
                  <Gauge size={14} />测试
                </button>
              </div>
            </div>
          );
        })}
      </section>

      {editing && (
        <SpeedSiteDialog
          site={editing === "new" ? null : editing}
          onOpenChange={(open) => !open && setEditing(null)}
          onSaved={(value) => {
            updateSites(value);
            setEditing(null);
          }}
        />
      )}
      <DeleteSpeedSiteDialog
        site={deleting}
        onOpenChange={(open) => !open && setDeleting(null)}
        onDeleted={(value) => {
          updateSites(value);
          setDeleting(null);
        }}
      />
    </div>
  );
}

const legacySitePath = "M0 0";

function SpeedSiteDialog({
  site,
  onOpenChange,
  onSaved,
}: {
  site: SpeedTestSite | null;
  onOpenChange: (open: boolean) => void;
  onSaved: (sites: SpeedTestSite[]) => void;
}) {
  const [name, setName] = useState(site?.name ?? "");
  const [url, setUrl] = useState(site?.url ?? "");
  const [iconUrl, setIconUrl] = useState(site?.iconUrl ?? "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const value = await networkCommandData(
        commands.saveNetworkSpeedSite({
          id: site?.id ?? null,
          name,
          url,
          iconUrl: iconUrl || null,
          svgPath: site?.svgPath || legacySitePath,
        }),
      );
      onSaved(value);
      showSaveSuccessToast(site ? "测速站点已更新。" : "测速站点已添加。");
    } catch (saveError) {
      setError(networkErrorMessage(saveError));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog.Root open onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content network-site-dialog workspace-dialog">
          <Dialog.Title>{site ? "编辑测速站点" : "新增测速站点"}</Dialog.Title>
          <Dialog.Description>网址仅允许 HTTPS 公网地址；图标必须填写站点官方发布的 HTTPS SVG 地址。</Dialog.Description>
          <form className="network-site-form" onSubmit={submit}>
            <label>名称<input value={name} maxLength={40} required autoFocus onChange={(event) => setName(event.target.value)} /></label>
            <label>网址<input type="url" value={url} maxLength={512} required placeholder="https://example.com/test.bin" onChange={(event) => setUrl(event.target.value)} /></label>
            <label>官方 SVG 图标<input type="url" value={iconUrl} maxLength={512} required placeholder="https://example.com/logo.svg" onChange={(event) => setIconUrl(event.target.value)} /></label>
            {error && <p className="form-error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary" disabled={saving}>取消</Dialog.Close>
              <button className="button button--primary" type="submit" disabled={saving}>
                {saving && <LoaderCircle className="is-spinning" size={14} />}{saving ? "保存中" : "保存"}
              </button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function DeleteSpeedSiteDialog({
  site,
  onOpenChange,
  onDeleted,
}: {
  site: SpeedTestSite | null;
  onOpenChange: (open: boolean) => void;
  onDeleted: (sites: SpeedTestSite[]) => void;
}) {
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const remove = async () => {
    if (!site) return;
    setDeleting(true);
    setError(null);
    try {
      const value = await networkCommandData(commands.deleteNetworkSpeedSite({ id: site.id }));
      onDeleted(value);
      toast.success("测速站点已删除");
    } catch (deleteError) {
      setError(networkErrorMessage(deleteError));
    } finally {
      setDeleting(false);
    }
  };
  return (
    <AlertDialog.Root open={Boolean(site)} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="dialog-overlay" />
        <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
          <AlertDialog.Title>删除测速站点</AlertDialog.Title>
          <AlertDialog.Description>将删除“{site?.name}”的名称、网址和图标设置，不影响历史网络数据。</AlertDialog.Description>
          {error && <p className="form-error" role="alert">{error}</p>}
          <div className="dialog-actions">
            <AlertDialog.Cancel className="button button--secondary" disabled={deleting}>取消</AlertDialog.Cancel>
            <AlertDialog.Action className="button button--destructive" disabled={deleting} onClick={(event) => { event.preventDefault(); void remove(); }}>
              {deleting ? "删除中" : "删除"}
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

function LatencySiteDialog({
  site,
  onOpenChange,
  onSaved,
}: {
  site: NetworkLatencySite | null;
  onOpenChange: (open: boolean) => void;
  onSaved: (sites: NetworkLatencySite[]) => void;
}) {
  const [name, setName] = useState(site?.name ?? "");
  const [url, setUrl] = useState(site?.url ?? "");
  const [iconUrl, setIconUrl] = useState(site?.iconUrl ?? "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const sites = await networkCommandData(
        commands.saveNetworkLatencySite({
          id: site?.id ?? null,
          name,
          url,
          iconUrl: iconUrl || null,
          iconName: name,
        }),
      );
      onSaved(sites);
      showSaveSuccessToast(site ? "延迟检测站点已更新。" : "延迟检测站点已添加。");
    } catch (saveError) {
      setError(networkErrorMessage(saveError));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog.Root open onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content network-site-dialog workspace-dialog" aria-describedby={undefined}>
          <Dialog.Title>{site ? "编辑延迟检测站点" : "新增延迟检测站点"}</Dialog.Title>
          <form className="network-site-form" onSubmit={submit}>
            <label>名称<input value={name} maxLength={40} required autoFocus onChange={(event) => setName(event.target.value)} /></label>
            <label>网址<input type="url" value={url} maxLength={512} required placeholder="https://example.com/health" onChange={(event) => setUrl(event.target.value)} /></label>
            <label>官方 SVG 图标<input type="url" value={iconUrl} maxLength={512} required placeholder="https://example.com/logo.svg" onChange={(event) => setIconUrl(event.target.value)} /></label>
            {error && <p className="form-error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary" disabled={saving}>取消</Dialog.Close>
              <button className="button button--primary" type="submit" disabled={saving}>{saving && <LoaderCircle className="is-spinning" size={14} />}{saving ? "保存中" : "保存"}</button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function DeleteLatencySiteDialog({
  site,
  onOpenChange,
  onDeleted,
}: {
  site: NetworkLatencySite | null;
  onOpenChange: (open: boolean) => void;
  onDeleted: (sites: NetworkLatencySite[]) => void;
}) {
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const remove = async () => {
    if (!site) return;
    setDeleting(true);
    setError(null);
    try {
      onDeleted(await networkCommandData(commands.deleteNetworkLatencySite({ id: site.id })));
      toast.success("延迟检测站点已删除");
    } catch (deleteError) {
      setError(networkErrorMessage(deleteError));
    } finally {
      setDeleting(false);
    }
  };
  return (
    <AlertDialog.Root open={Boolean(site)} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="dialog-overlay" />
        <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
          <AlertDialog.Title>删除延迟检测站点</AlertDialog.Title>
          <AlertDialog.Description>将删除“{site?.name}”的名称、网址和图标名称。</AlertDialog.Description>
          {error && <p className="form-error" role="alert">{error}</p>}
          <div className="dialog-actions">
            <AlertDialog.Cancel className="button button--secondary" disabled={deleting}>取消</AlertDialog.Cancel>
            <AlertDialog.Action className="button button--destructive" disabled={deleting} onClick={(event) => { event.preventDefault(); void remove(); }}>{deleting ? "删除中" : "删除"}</AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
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

function speedTone(
  result: SpeedTestResult | undefined,
  testing: boolean,
): "waiting" | "green" | "blue" | "yellow" | "red" {
  if (testing || !result) return "waiting";
  if (!result.success || result.latencyMs === null) return "red";
  if (result.latencyMs <= 300) return "green";
  if (result.latencyMs <= 1000) return "blue";
  return "yellow";
}

function WifiPanel() {
  const wifi = useQuery({
    queryKey: wifiKey,
    queryFn: () => networkCommandData(commands.listSavedWifiProfiles()),
    staleTime: 0,
    retry: false,
  });
  const [target, setTarget] = useState<SavedWifiProfile | null>(null);
  const [revealing, setRevealing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reveal = async () => {
    if (!target) return;
    setRevealing(true);
    setError(null);
    try {
      await networkCommandData(
        commands.showSavedWifiPassword({ profileId: target.profileId, acknowledged: true }),
      );
      setTarget(null);
    } catch (revealError) {
      setError(networkErrorMessage(revealError));
    } finally {
      setRevealing(false);
    }
  };

  if (wifi.isPending && !wifi.data) {
    return <NetworkState icon={<LoaderCircle className="is-spinning" size={22} />}>正在读取 Windows WLAN 配置…</NetworkState>;
  }
  if (wifi.isError && !wifi.data) {
    return (
      <NetworkState icon={<Wifi size={24} />} title="无法读取已保存 Wi-Fi">
        <span>{networkErrorMessage(wifi.error)}</span>
        <button className="button button--primary" type="button" onClick={() => void wifi.refetch()}>重试</button>
      </NetworkState>
    );
  }

  return (
    <div className="network-section">
      <div className="network-section-toolbar">
        <h2>已保存的 Wi-Fi</h2>
        <button className="button button--secondary" type="button" disabled={wifi.isFetching} onClick={() => void wifi.refetch()}>
          <RefreshCw className={wifi.isFetching ? "is-spinning" : undefined} size={14} />刷新
        </button>
      </div>
      <section className="network-panel network-wifi-list" aria-label="已保存 Wi-Fi 列表">
        {(wifi.data ?? []).map((profile) => (
          <div className="network-wifi-row" key={profile.profileId}>
            <span className="network-wifi-icon"><Wifi size={17} aria-hidden="true" /></span>
            <div><strong>{profile.name}</strong><span>{profile.adapterName}</span></div>
            <span className="network-password-state"><KeyRound size={13} />密码受 Windows 保护</span>
            <button className="button button--secondary" type="button" onClick={() => setTarget(profile)}>
              <Eye size={14} />显示密码
            </button>
          </div>
        ))}
        {(wifi.data?.length ?? 0) === 0 && (
          <div className="network-empty"><Router size={22} /><strong>没有已保存的 Wi-Fi</strong><span>Windows WLAN 服务未返回任何用户配置。</span></div>
        )}
      </section>

      <AlertDialog.Root open={Boolean(target)} onOpenChange={(open) => !open && !revealing && setTarget(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
            <AlertDialog.Title>显示“{target?.name}”的密码</AlertDialog.Title>
            <AlertDialog.Description>
              密码将出现在 Windows 原生窗口中。请先停止不受信任的屏幕共享，并确认附近没有旁观者。
            </AlertDialog.Description>
            {error && <p className="form-error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary" disabled={revealing}>取消</AlertDialog.Cancel>
              <AlertDialog.Action className="button button--primary" disabled={revealing} onClick={(event) => { event.preventDefault(); void reveal(); }}>
                {revealing && <LoaderCircle className="is-spinning" size={14} />}{revealing ? "等待关闭密码窗口" : "确认显示"}
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </div>
  );
}

function NetworkState({
  icon,
  title,
  children,
}: {
  icon: ReactNode;
  title?: string;
  children: ReactNode;
}) {
  return (
    <div className="network-state">
      {icon}
      {title && <h2>{title}</h2>}
      {children}
    </div>
  );
}
