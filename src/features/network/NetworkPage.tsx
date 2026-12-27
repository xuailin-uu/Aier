import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import { runWorkspaceOperation, usePageValue, useWorkspaceLease, useWorkspaceTabLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronUp,
  CircleGauge,
  Copy,
  Globe2,
  LoaderCircle,
  MapPin,
  Network,
  Plus,
  RefreshCw,
  Router,
  ShieldCheck,
  ShieldAlert,
  Wifi,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { toast } from "sonner";

import * as Tabs from "../../components/ui/ResponsiveTabs";
import { SearchField } from "../../components/ui/SearchField";
import { commands } from "../../lib/ipc/bindings";
import type {
  NetworkDetailsSnapshot,
  NetworkEgressSource,
  NetworkLatencySite,
  NetworkTrafficSnapshot,
  SpeedTestSite,
} from "../../lib/ipc/bindings";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ToggleGroup,
  ToggleGroupItem,
  showSaveSuccessToast,
} from "../../components/ui";
import { networkCommandData, networkErrorMessage } from "./ipc";
import { useNetworkTestSeries } from "./use-network-test-series";
import { NetworkTestCards, NetworkTestLegend } from "./NetworkTestCards";
import { networkSpeedSitesQueryOptions, useNetworkTraffic } from "./preload";
import {
  adapterAddresses,
  adapterStatusLabel,
  appendTrafficPoint,
  formatLinkSpeed,
  formatBytes,
  formatRate,
  riskScoreLabel,
  trafficPath,
  trafficPointsForRange,
  trafficTimeLabel,
  trafficVolumeForRange,
  type TrafficPoint,
} from "./model";
import "./network.css";

const detailsKey = ["network-details"] as const;
const sitesKey = ["network-speed-sites"] as const;
const latencySitesKey = ["network-latency-sites"] as const;
const wifiKey = ["saved-wifi-profiles"] as const;

type NetworkSection = "monitor" | "proxy";

export function NetworkPage() {
  const pageRef = useRef<HTMLDivElement>(null);
  const paneVisible = useWorkspaceVisible();
  const [intersecting, setIntersecting] = useState(false);
  const visible = paneVisible && intersecting;
  const [section, setSection] = usePageValue<NetworkSection>("/system/network", "section", "monitor");
  const [egressSource, setEgressSource] = usePageValue<NetworkEgressSource>("/system/network", "egress", "automatic");
  const [manualRefreshing, setManualRefreshing] = useState(false);
  const refreshLock = useRef(false);
  const [history, setHistory] = useState<TrafficPoint[]>([]);
  const snapshot = useNetworkTraffic(visible, 1000);
  const details = useQuery({
    queryKey: [...detailsKey, egressSource],
    queryFn: () => networkCommandData(commands.getNetworkDetails({ source: egressSource })),
    enabled: visible && section === "proxy",
    subscribed: visible && section === "proxy",
    staleTime: 60_000,
    retry: 1,
  });

  useEffect(() => {
    if (!paneVisible) {
      setIntersecting(false);
      return;
    }
    const element = pageRef.current;
    if (!element || typeof IntersectionObserver === "undefined") {
      setIntersecting(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => setIntersecting(entries.some((entry) => entry.isIntersecting)),
      { threshold: 0.01 },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [paneVisible]);

  useEffect(() => {
    // There is no continuous series across a hidden interval. A stale cached
    // sample may be displayed while refreshing but must not seed a new chart.
    if (!visible) {
      setHistory([]);
      return;
    }
    if (!snapshot.data || snapshot.isStale) return;
    setHistory((points) =>
      appendTrafficPoint(points, {
        sampledAt: snapshot.data.sampledAt,
        upload: snapshot.data.uploadBytesPerSecond,
        download: snapshot.data.downloadBytesPerSecond,
      }),
    );
  }, [visible, snapshot.data, snapshot.isStale]);

  const refresh = async () => {
    if (refreshLock.current) return;
    refreshLock.current = true;
    setManualRefreshing(true);
    try {
      await Promise.all([snapshot.refetch(), section === "proxy" ? details.refetch() : Promise.resolve()]);
    } finally {
      refreshLock.current = false;
      setManualRefreshing(false);
    }
  };

  return (
    <Tabs.Root className="network-page" ref={pageRef} value={section} onValueChange={value => {
      if (value === "monitor" || value === "proxy") setSection(value);
    }}>
      <header className="network-header">
        <Tabs.List aria-label="网络功能">
          <Tabs.Trigger value="monitor"><Activity size={14} aria-hidden="true" />流量与配置</Tabs.Trigger>
          <Tabs.Trigger value="proxy"><ShieldCheck size={14} aria-hidden="true" />代理检测</Tabs.Trigger>
        </Tabs.List>
        <div className="network-header-actions">
          <button className="icon-button" type="button" aria-label="刷新网络信息" title="刷新网络信息" aria-busy={manualRefreshing} disabled={manualRefreshing} onClick={() => void refresh()}>
            <RefreshCw size={16} aria-hidden="true" />
          </button>
          <Dialog.Root>
            <Dialog.Trigger asChild>
              <button type="button" className="icon-button" title="已保存的 Wi-Fi" aria-label="已保存的 Wi-Fi">
                <Wifi size={16} aria-hidden="true" />
              </button>
            </Dialog.Trigger>
            <Dialog.Portal>
              <Dialog.Overlay className="dialog-overlay" />
              <Dialog.Content className="dialog-content workspace-dialog network-wifi-dialog system-scroll-surface">
                <WifiPanel />
                <div className="dialog-actions">
                  <Dialog.Close className="button button--secondary">关闭</Dialog.Close>
                </div>
              </Dialog.Content>
            </Dialog.Portal>
          </Dialog.Root>
        </div>
      </header>

      <main className="network-content">
        <Tabs.Content value="monitor">
          <MonitorPanel
            active={visible}
            snapshot={snapshot.data}
            history={history}
            loading={snapshot.isPending && !snapshot.data}
            error={snapshot.isError && !snapshot.data ? networkErrorMessage(snapshot.error) : null}
            onRetry={() => void snapshot.refetch()}
          />
        </Tabs.Content>
        <Tabs.Content value="proxy">
          <ProxyPanel
            active={visible}
            source={egressSource}
            onSourceChange={setEgressSource}
            details={details.data}
            loading={details.isPending && !details.data}
            error={details.isError && !details.data ? networkErrorMessage(details.error) : null}
            refreshing={manualRefreshing}
            onRefresh={() => void refresh()}
          />
        </Tabs.Content>
      </main>
    </Tabs.Root>
  );
}

function MonitorPanel({
  active,
  snapshot,
  history,
  loading,
  error,
  onRetry,
}: {
  active: boolean;
  snapshot: NetworkTrafficSnapshot | undefined;
  history: readonly TrafficPoint[];
  loading: boolean;
  error: string | null;
  onRetry: () => void;
}) {
  const [range, setRange] = usePageValue<60 | 300 | 600>("/system/network", "range", 60);
  // A site dialog can outlive the traffic cache. Once mounted, keep its
  // owner at the same tree position while a new sample is being obtained.
  const [hasSites, setHasSites] = useState(!!snapshot);
  useEffect(() => { if (snapshot) setHasSites(true); }, [snapshot]);
  const state = loading
    ? <NetworkState icon={<LoaderCircle className="is-spinning" size={22} />}>正在采集网络状态…</NetworkState>
    : error ? (
      <NetworkState icon={<ShieldAlert size={24} />} title="无法读取网络状态">
        <span>{error}</span>
        <button className="button button--primary" type="button" onClick={onRetry}>重试</button>
      </NetworkState>
    ) : null;
  if (!snapshot && !hasSites) return state;
  const selectedHistory = trafficPointsForRange(history, range);
  const volume = trafficVolumeForRange(selectedHistory);
  const rangeLabel = range === 60 ? "最近 60 秒" : range === 300 ? "最近 5 分钟" : "最近 10 分钟";

  return (
    <div className="network-monitor">
      {!snapshot ? state : active && <>
      <section className="network-metrics" aria-label="实时网络摘要">
        <Metric icon={<ArrowDown />} label="下载速度" value={formatRate(snapshot.downloadBytesPerSecond)} tone="download" />
        <Metric icon={<ArrowUp />} label="上传速度" value={formatRate(snapshot.uploadBytesPerSecond)} tone="upload" />
        <Metric icon={<Activity />} label="活跃连接" value={snapshot.activeConnections.toLocaleString()} tone="connections" />
        <Metric icon={<ArrowDown />} label={`下载量 · ${rangeLabel}`} value={formatBytes(volume.download)} tone="download" />
        <Metric icon={<ArrowUp />} label={`上传量 · ${rangeLabel}`} value={formatBytes(volume.upload)} tone="upload" />
      </section>

      <section className="network-monitor-grid">
        <TrafficChart points={selectedHistory} range={range} onRangeChange={setRange} />
        <AdapterPanel snapshot={snapshot} />
      </section>
      </>}

      <SpeedTestPanel active={active && !!snapshot} />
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
  tone?: "download" | "upload" | "connections";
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
          <ToggleGroup
            className="network-range-toggle"
            type="single"
            value={String(range)}
            aria-label="实时流量时间范围"
            onValueChange={(value) => {
              if (value === "60" || value === "300" || value === "600") onRangeChange(Number(value) as 60 | 300 | 600);
            }}
          >
            {([
              [60, "60 秒"],
              [300, "5 分钟"],
              [600, "10 分钟"],
            ] as const).map(([value, label]) => (
              <ToggleGroupItem key={value} value={String(value)} aria-label={label}>{label}</ToggleGroupItem>
            ))}
          </ToggleGroup>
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
          <svg viewBox={`0 0 ${width} ${height}`} role="img" aria-label={`最近 ${range} 秒上传和下载速度折线图`} preserveAspectRatio="none">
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
  const [selectedId, setSelectedId] = usePageValue("/system/network", "adapter", primaryId);

  useEffect(() => {
    setSelectedId((current) =>
      adapters.some((adapter) => adapter.id === current) ? current : primaryId,
    );
  }, [adapters, primaryId]);

  const selected = adapters.find((adapter) => adapter.id === selectedId) ?? adapters[0];
  const addresses = selected ? adapterAddresses(selected) : { ipv4: [], ipv6: [] };
  const [ipv6Expanded, setIpv6Expanded] = usePageValue("/system/network", "ipv6Expanded", false);
  const visibleIpv6 = ipv6Expanded ? addresses.ipv6 : addresses.ipv6.slice(0, 1);

  return (
    <section className="network-panel network-adapter-panel" aria-label="网络适配器详情">
      <div className="network-panel__heading network-adapter-heading">
        <h2>网络适配器</h2>
        {selected && (
          <Select value={selected.id} onValueChange={(id) => { setSelectedId(id); setIpv6Expanded(false); }}>
            <SelectTrigger className="network-adapter-select" size="sm" aria-label="选择网络适配器" title={selected.name}>
              <SelectValue>
                <span className="network-adapter-option">
                  {selected.isPrimary && <span className="network-adapter-live-dot" role="img" aria-label="正在使用" />}
                  <span className="network-adapter-option__name">{selected.name}</span>
                </span>
              </SelectValue>
            </SelectTrigger>
            <SelectContent align="end" className="network-adapter-options">
              {adapters.map((adapter) => (
                <SelectItem value={adapter.id} key={adapter.id} textValue={adapter.name} title={adapter.name}>
                  <span className="network-adapter-option">
                    {adapter.isPrimary && <span className="network-adapter-live-dot" role="img" aria-label="正在使用" />}
                    <span className="network-adapter-option__name">{adapter.name}</span>
                  </span>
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
              <span title={selected.description}>{selected.description}</span>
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
              value={visibleIpv6[0] || "—"}
              mono
              action={addresses.ipv6.length > 1 ? (
                <button className="icon-button" type="button" aria-expanded={ipv6Expanded} aria-label={ipv6Expanded ? "收起 IPv6 地址" : `展开全部 ${addresses.ipv6.length} 个 IPv6 地址`} title={ipv6Expanded ? "收起 IPv6 地址" : "展开 IPv6 地址"} onClick={() => setIpv6Expanded((expanded) => !expanded)}>
                  {ipv6Expanded ? <ChevronUp size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" />}
                </button>
              ) : undefined}
            />
            {visibleIpv6.slice(1).map((address) => <Definition key={address} label="IPv6 地址" value={address} mono />)}
            <Definition label="默认网关" value={selected.gateways.join(" · ") || "—"} mono />
            <Definition
              label="链接速度"
              value={formatLinkSpeed(selected.receiveLinkSpeedBps, selected.transmitLinkSpeedBps)}
              mono
            />
            <Definition
              label="实时流量"
              value={<span className="network-transfer"><ArrowDown className="is-download" size={14} aria-label="下载" />{formatRate(selected.downloadBytesPerSecond)}<span>·</span><ArrowUp className="is-upload" size={14} aria-label="上传" />{formatRate(selected.uploadBytesPerSecond)}</span>}
              mono
            />
            <Definition
              label="累计流量"
              value={<span className="network-transfer"><ArrowDown className="is-download" size={14} aria-label="下载" />{formatBytes(selected.downloadedBytes)}<span>·</span><ArrowUp className="is-upload" size={14} aria-label="上传" />{formatBytes(selected.uploadedBytes)}</span>}
              mono
            />
            <Definition
              label="IP 配置"
              value={selected.dhcpEnabled === null ? "未知" : selected.dhcpEnabled ? "DHCP" : "静态配置"}
            />
          </dl>
        </>
      ) : (
        <div className="empty-panel network-empty">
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
  value: ReactNode;
  mono?: boolean;
  action?: ReactNode;
}) {
  return (
    <div>
      <dt>{label}</dt>
      <dd className={mono ? "is-mono" : undefined}><span title={typeof value === "string" ? value : undefined}>{value}</span>{action}</dd>
    </div>
  );
}

function ProxyPanel({ active, source, onSourceChange, details, loading, error, refreshing, onRefresh }: {
  active: boolean;
  source: NetworkEgressSource;
  onSourceChange: (source: NetworkEgressSource) => void;
  details: NetworkDetailsSnapshot | undefined;
  loading: boolean;
  error: string | null;
  refreshing: boolean;
  onRefresh: () => void;
}) {
  const egress = details?.egress;
  const riskScore = egress?.riskScore ?? null;
  const pending = loading ? "正在检测…" : "不可用";
  const location = [egress?.country ?? egress?.countryCode, egress?.region, egress?.city].filter(Boolean).join(" · ");
  const risk = riskScore !== null ? `${riskScore} / 100 · ${riskScoreLabel(riskScore)}`
    : loading ? pending : egress?.address.includes(":") ? "IPv6 未评分" : "数据源未提供评分";
  const networkType = egress?.networkType ?? (loading ? pending : "数据源未提供分类");
  return (
    <div className="network-section network-proxy-section">
      <div className="network-section-toolbar">
        <div><h2>代理与公网出口</h2><p>出口与注册信息按来源展示，第三方风险评分仅供诊断参考。</p></div>
        <div className="network-section-actions">
          <Select value={source} onValueChange={(value) => onSourceChange(value as NetworkEgressSource)}>
            <SelectTrigger className="network-egress-source-select" aria-label="出口信息数据源" title="切换出口信息数据源"><SelectValue /></SelectTrigger>
            <SelectContent align="end">
              {([ ["automatic", "自动 · 多源补全"], ["ipPure", "IPPure + RIPE NCC"], ["cloudflare", "Cloudflare + RIPE NCC"], ["ipwhois", "ipwho.is + RIPE NCC"] ] satisfies [NetworkEgressSource, string][]).map(([value, label]) => <SelectItem key={value} value={value}>{label}</SelectItem>)}
            </SelectContent>
          </Select>
          <button className="icon-button" type="button" aria-label="重新检测公网出口" title="重新检测公网出口" aria-busy={refreshing || loading} disabled={refreshing || loading} onClick={onRefresh}>
            <RefreshCw size={16} aria-hidden="true" />
          </button>
        </div>
      </div>
      {error && <p className="form-error" role="alert">{error}</p>}
      <section className="network-proxy-metrics" aria-label="公网出口摘要">
        <ProxyMetric icon={<Globe2 />} iconTone="blue" label="公网出口" value={egress?.address ?? details?.egressMessage ?? pending} mono />
        <ProxyMetric icon={<ShieldCheck />} iconTone="amber" label="IP 风险" value={risk} description={egress?.riskMessage ?? (egress?.riskSource ? `评分来源：${egress.riskSource}` : undefined)} tone={riskScore === null ? undefined : riskScore <= 40 ? "success" : riskScore <= 60 ? "warning" : "danger"} />
        <ProxyMetric icon={<Network />} iconTone="cyan" label="网络类型" value={networkType} description={egress?.networkTypeSource ? `分类来源：${egress.networkTypeSource}` : "仅展示数据源明确提供的分类，不根据 ASN 或运营商名称推测。"} />
        <ProxyMetric icon={<MapPin />} iconTone="purple" label="地理位置" value={location || pending} />
      </section>
      <section className="network-proxy-grid">
        <div className="network-panel">
          <div className="network-panel__heading"><div><h2>出口详情</h2><p>{egress ? `数据源 ${egress.source}` : loading ? "正在查询出口与注册信息…" : "未获取到公网出口"}</p></div><Globe2 size={18} aria-hidden="true" /></div>
          <dl className="network-definition-list">
            <Definition label="IP 地址" value={egress?.address ?? pending} mono />
            <Definition label="ASN / 组织" value={[egress?.asn ? `AS${egress.asn}` : null, egress?.organization].filter(Boolean).join(" · ") || "—"} />
            <Definition label="运营商" value={egress?.isp ?? "—"} />
            <Definition label="网络域名" value={egress?.connectionDomain ?? "—"} mono />
            <Definition label="路由前缀" value={egress?.prefix ?? "—"} mono />
            <Definition label="地理位置" value={location || "—"} />
            <Definition label="洲 / 邮编" value={[egress?.continent, egress?.postalCode].filter(Boolean).join(" · ") || "—"} />
            <Definition label="时区" value={egress?.timezone ?? "—"} mono />
            <Definition label="经纬度" value={egress?.latitude != null && egress.longitude != null ? `${egress.latitude}, ${egress.longitude}` : "—"} mono />
            <Definition label="广播属性" value={egress?.isBroadcast == null ? "数据源未提供" : egress.isBroadcast ? "广播 IP" : "非广播 IP"} />
            <Definition label="风险来源" value={egress?.riskSource ?? (loading ? pending : "公开服务未提供")} />
            <Definition label="分类来源" value={egress?.networkTypeSource ?? (loading ? pending : "公开服务未提供")} />
          </dl>
          {egress?.riskMessage && <p className="network-source-note">{egress.riskMessage}</p>}
          {egress?.messages.map((message) => <p className="network-source-note" key={message}>{message}</p>)}
          {egress && egress.observations.length > 1 && <dl className="network-definition-list">{egress.observations.map((item) => <Definition key={`${item.source}:${item.address}`} label={item.source} value={item.address} mono />)}</dl>}
        </div>
        <div className="network-panel">
          <div className="network-panel__heading"><div><h2>系统代理</h2><p>{details?.proxy.source ?? "Windows Internet Settings"}</p></div><ShieldCheck size={18} aria-hidden="true" /></div>
          <dl className="network-definition-list">
            <div><dt>代理状态</dt><dd><span className={`network-status ${details?.proxy.enabled ? "is-warning" : "is-success"}`}>{!details ? pending : details.proxy.enabled ? "已启用" : "未启用"}</span></dd></div>
            <Definition label="代理服务器" value={details?.proxy.server ?? "—"} mono />
            <Definition label="自动配置" value={details?.proxy.autoConfigUrl ?? "—"} mono />
            <Definition label="代理例外" value={details?.proxy.bypass ?? "—"} mono />
            <Definition label="Cloudflare 节点" value={egress?.edgeLocation ?? "—"} />
            <Definition label="HTTP / TLS" value={[egress?.httpProtocol, egress?.tlsVersion].filter(Boolean).join(" · ") || "—"} mono />
            <Definition label="WARP 状态" value={egress?.warp ?? "—"} />
          </dl>
        </div>
      </section>
      <LatencyTestPanel active={active} />
    </div>
  );
}

function LatencyTestPanel({ active }: { active: boolean }) {
  const queryClient = useQueryClient();
  const sites = useQuery({ queryKey: latencySitesKey, enabled: active, queryFn: () => networkCommandData(commands.listNetworkLatencySites()) });
  const { running, results, run, setResults } = useNetworkTestSeries(active, sites.data, "latency", probeLatencySite);
  const [editing, setEditing] = useState<NetworkLatencySite | "new" | null>(null);
  const [deleting, setDeleting] = useState<NetworkLatencySite | null>(null);
  useWorkspaceTabLease("/system/network", !!editing || !!deleting);
  const update = (value: NetworkLatencySite[]) => {
    const unchanged = new Set(value.filter((site) => sites.data?.some((old) => old.id === site.id && old.url === site.url)).map((site) => site.id));
    setResults((current) => new Map([...current].filter(([id]) => unchanged.has(id))));
    queryClient.setQueryData(latencySitesKey, value);
  };
  return <section className="network-speed-section network-latency-section" aria-label="外网延迟检测">
    <div className="network-section-toolbar">
      <h2>外网延迟</h2>
      <div className="network-section-actions">
        <button className="icon-button" type="button" aria-label="新增延迟检测站点" title="新增延迟检测站点" disabled={running.size > 0} onClick={() => setEditing("new")}><Plus size={16} aria-hidden="true" /></button>
        <button className="icon-button icon-button--primary" type="button" aria-label="重新测试外网延迟" title={running.size > 0 ? `正在测试 ${running.size} 个站点` : "重新测试外网延迟"} aria-busy={running.size > 0} disabled={running.size > 0 || !sites.data?.length} onClick={() => run((sites.data ?? []).map((site) => site.id))}><CircleGauge size={16} aria-hidden="true" /></button>
      </div>
    </div>
    <div className="network-speed-meta"><p>进入后自动测试全部站点 · 每站连续 8 次 · HTTP 响应头延迟</p><NetworkTestLegend /></div>
    {sites.isPending && <p className="network-source-note" role="status">正在读取检测站点…</p>}
    {sites.isError && <div className="empty-panel network-state"><span>{networkErrorMessage(sites.error)}</span><button className="button button--secondary" type="button" onClick={() => void sites.refetch()}>重试</button></div>}
    {active && <NetworkTestCards sites={sites.data ?? []} results={results} running={running} run={run}
      onEdit={(id) => { const site = sites.data?.find((value) => value.id === id); if (site) setEditing(site); }}
      onRemove={(id) => { const site = sites.data?.find((value) => value.id === id); if (site) setDeleting(site); }} />}
    {sites.data?.length === 0 && <div className="empty-panel network-empty"><Globe2 size={22} aria-hidden="true" /><strong>暂无外网检测站点</strong><span>点击右上角加号添加 HTTPS 站点。</span></div>}
    {editing && <LatencySiteDialog site={editing === "new" ? null : editing} onOpenChange={(open) => !open && setEditing(null)} onSaved={(value) => { update(value); setEditing(null); }} />}
    <DeleteLatencySiteDialog site={deleting} onOpenChange={(open) => !open && setDeleting(null)} onDeleted={(value) => { update(value); setDeleting(null); }} />
  </section>;
}

function ProxyMetric({
  icon,
  label,
  value,
  mono = false,
  tone,
  iconTone,
  description,
}: {
  icon: ReactNode;
  label: string;
  value: string;
  mono?: boolean;
  iconTone: "blue" | "amber" | "cyan" | "purple";
  description?: string | undefined;
  tone?: "success" | "warning" | "danger" | undefined;
}) {
  return (
    <div className={`network-proxy-metric network-proxy-metric--${iconTone}${tone ? ` is-${tone}` : ""}`}>
      <span className="network-proxy-metric__icon">{icon}</span>
      <span>{label}</span>
      <strong className={mono ? "is-mono" : undefined} title={description ?? value}>{value}</strong>
    </div>
  );
}

async function probeSpeedSite(id: string) {
  const response = await networkCommandData(commands.runNetworkSpeedTests({ siteIds: [id] }));
  const result = response.find((sample) => sample.siteId === id);
  if (!result) throw new Error("测速结果缺失");
  return result;
}

async function probeLatencySite(id: string) {
  const response = await networkCommandData(commands.runNetworkLatencyTests({ siteId: id }));
  const result = response.find((sample) => sample.id === id);
  if (!result) throw new Error("延迟检测结果缺失");
  return { siteId: result.id, testedAt: result.testedAt, success: result.success, latencyMs: result.latencyMs, timedOut: result.timedOut, message: result.message };
}

function SpeedTestPanel({ active }: { active: boolean }) {
  const queryClient = useQueryClient();
  const sites = useQuery({
    ...networkSpeedSitesQueryOptions(), enabled: active,
  });
  const { running, results, setResults, run } = useNetworkTestSeries(active, sites.data, "speed", probeSpeedSite);
  const [editing, setEditing] = useState<SpeedTestSite | "new" | null>(null);
  const [deleting, setDeleting] = useState<SpeedTestSite | null>(null);
  useWorkspaceTabLease("/system/network", !!editing || !!deleting);

  const updateSites = (value: SpeedTestSite[]) => {
    const unchanged = new Set(value.filter((site) => sites.data?.some((previous) => previous.id === site.id && previous.url === site.url)).map((site) => site.id));
    setResults((current) => new Map([...current].filter(([id]) => unchanged.has(id))));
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
          <button className="icon-button" type="button" aria-label="新增测速站点" title="新增测速站点" disabled={running.size > 0} onClick={() => setEditing("new")}>
            <Plus size={16} aria-hidden="true" />
          </button>
          <button
            className="button button--primary"
            type="button"
            disabled={running.size > 0 || !sites.data?.length}
            onClick={() => run((sites.data ?? []).map((site) => site.id))}
          >
            {running.size > 0 ? <LoaderCircle className="is-spinning" size={14} /> : <CircleGauge size={14} />}
            {running.size > 0 ? `正在测试 ${running.size} 个站点` : "重新测速"}
          </button>
        </div>
      </div>

      <div className="network-speed-meta">
        <p>进入后自动并发全部站点 · 每站连续测试 8 次</p>
        <NetworkTestLegend />
      </div>
      {active && <NetworkTestCards sites={sites.data ?? []} results={results} running={running} run={run}
        onEdit={(id) => { const site = sites.data?.find((value) => value.id === id); if (site) setEditing(site); }}
        onRemove={(id) => { const site = sites.data?.find((value) => value.id === id); if (site) setDeleting(site); }}
      />}

      {sites.data?.length === 0 && <div className="empty-panel network-empty"><Globe2 size={22} aria-hidden="true" /><strong>暂无测速站点</strong><span>点击右上角加号添加站点。</span></div>}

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
  useWorkspaceLease("/system/network", saving, "pending");
  useWorkspaceTabDraft("/system/network",
    name !== (site?.name ?? "") || url !== (site?.url ?? "") || iconUrl !== (site?.iconUrl ?? ""),
    "站点配置有未保存的修改。", () => { if (!saving) onOpenChange(false); });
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
    <Dialog.Root open onOpenChange={open => { if (!saving) onOpenChange(open); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content network-site-dialog workspace-dialog">
          <Dialog.Title>{site ? "编辑测速站点" : "新增测速站点"}</Dialog.Title>
          <Dialog.Description>使用站点的 favicon 或轻量探测端点；根网址自动请求 /favicon.ico，仅允许 HTTPS。可保留内置图标，或填写 HTTPS SVG 地址；留空使用站点首字。</Dialog.Description>
          <form className="network-site-form" onSubmit={submit}>
            <label>名称<input value={name} maxLength={40} required autoFocus onChange={(event) => setName(event.target.value)} /></label>
            <label>网址<input type="url" value={url} maxLength={512} required placeholder="https://example.com/favicon.ico" onChange={(event) => setUrl(event.target.value)} /></label>
            <label>站点图标<input value={iconUrl} maxLength={512} placeholder="https://example.com/logo.svg" onChange={(event) => setIconUrl(event.target.value)} /></label>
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
  useWorkspaceLease("/system/network", deleting, "pending");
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
    <AlertDialog.Root open={Boolean(site)} onOpenChange={open => { if (!deleting) onOpenChange(open); }}>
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
  useWorkspaceLease("/system/network", saving, "pending");
  useWorkspaceTabDraft("/system/network",
    name !== (site?.name ?? "") || url !== (site?.url ?? "") || iconUrl !== (site?.iconUrl ?? ""),
    "站点配置有未保存的修改。", () => { if (!saving) onOpenChange(false); });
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
    <Dialog.Root open onOpenChange={open => { if (!saving) onOpenChange(open); }}>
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
  useWorkspaceLease("/system/network", deleting, "pending");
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
    <AlertDialog.Root open={Boolean(site)} onOpenChange={open => { if (!deleting) onOpenChange(open); }}>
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

function WifiPanel() {
  const visible = useWorkspaceVisible();
  const wifi = useQuery({
    enabled: visible,
    gcTime: 0,
    queryKey: wifiKey,
    queryFn: () => networkCommandData(commands.listSavedWifiProfiles()),
    staleTime: 0,
    retry: false,
  });
  const [search, setSearch] = useState("");
  const [copying, setCopying] = useState<string | null>(null);
  const lock = useRef(false);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const keyword = search.trim().toLocaleLowerCase();
  const profiles = (wifi.data ?? []).filter(profile =>
    profile.name.toLocaleLowerCase().includes(keyword) || profile.adapterName.toLocaleLowerCase().includes(keyword));
  const virtual = useVirtualizer({
    count: profiles.length,
    enabled: visible,
    getScrollElement: () => list.current,
    getItemKey: index => profiles[index]!.profileId,
    estimateSize: () => 64,
    overscan: 5,
  });

  const copy = async (profileId: string) => {
    if (lock.current) return;
    lock.current = true;
    setCopying(profileId);
    try {
      await runWorkspaceOperation("/system/network", () =>
        networkCommandData(commands.copySavedWifiPassword({ profileId })));
      toast.success("Wi-Fi 密码已复制");
    } catch (error) {
      toast.error("无法复制 Wi-Fi 密码", { description: networkErrorMessage(error) });
    } finally {
      lock.current = false;
      setCopying(null);
    }
  };
  function filter(value: string) {
    setSearch(value);
    if (list.current) list.current.scrollTop = 0;
  }

  return <>
    <div className="network-wifi-heading">
      <Dialog.Title>已保存的 Wi-Fi</Dialog.Title>
      {wifi.data && <span className="badge" role="status">{keyword ? `匹配 ${profiles.length} / ${wifi.data.length}` : `共 ${profiles.length} 个网络`}</span>}
    </div>
    <Dialog.Description className="network-wifi-description">密码仅复制到剪贴板，Windows 可能会要求授权。</Dialog.Description>
    <div className="network-wifi-toolbar">
      <SearchField
        className="feature-sidebar-search" inputRef={input} type="search"
        aria-label="搜索已保存的 Wi-Fi"
        placeholder="搜索网络名称或网卡"
        value={search}
        onValueChange={filter}
      />
      <button className="icon-button" type="button" aria-label="刷新 Wi-Fi 列表" title="刷新"
        disabled={wifi.isFetching || !!copying} onClick={() => void wifi.refetch()}>
        <RefreshCw className={wifi.isFetching ? "is-spinning" : undefined} size={16} />
      </button>
    </div>
    {wifi.isError && <div className="form-error" role="alert">{networkErrorMessage(wifi.error)}
      <button type="button" className="button button--secondary" onClick={() => void wifi.refetch()}>重试</button>
    </div>}
    {(!wifi.isError || profiles.length > 0) && <div className="network-wifi-list" role="list" aria-label="已保存 Wi-Fi 列表" ref={list}>
      {wifi.isPending && <div className="loading-state network-empty" role="status">正在读取已保存的 Wi-Fi…</div>}
      {!wifi.isError && !wifi.isPending && profiles.length === 0 &&
        <div className="empty-panel network-empty" role="status">{keyword ? "没有匹配的网络" : "没有已保存的 Wi-Fi"}</div>}
      <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
        {virtual.getVirtualItems().map(item => {
          const profile = profiles[item.index]!;
          return <div role="listitem" className="network-wifi-row" key={profile.profileId}
            aria-setsize={profiles.length} aria-posinset={item.index + 1}
            style={{ top: item.start, height: item.size }}>
            <span className="network-wifi-icon"><Wifi size={17} aria-hidden="true" /></span>
            <div><strong title={profile.name}>{profile.name}</strong><span title={profile.adapterName}>{profile.adapterName}</span></div>
            <button className="button button--secondary" type="button" disabled={!!copying || wifi.isFetching}
              aria-label={`复制“${profile.name}”的密码`} onClick={() => void copy(profile.profileId)}>
              {copying === profile.profileId ? <LoaderCircle size={14} className="is-spinning" /> : <Copy size={14} />}复制密码
            </button>
          </div>;
        })}
      </div>
    </div>}
  </>;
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
    <div className="empty-panel network-state">
      {icon}
      {title && <h2>{title}</h2>}
      {children}
    </div>
  );
}
