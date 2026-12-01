import { lazy, Suspense, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  BookOpenText,
  Boxes,
  CalendarPlus,
  Clock3,
  Cloud,
  Hammer,
  History,
  ListChecks,
  LoaderCircle,
  Pencil,
  Package,
  Search,
  Settings2,
  Store,
  TestTube2,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog, Dialog, ScrollArea, Tabs } from "radix-ui";
import { useNavigate, useSearchParams } from "react-router-dom";
import { toast } from "sonner";

import {
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type McpPluginDetail,
  type McpInstallPlan,
  type McpPluginListFilter,
  type McpPluginSummary,
  type McpPluginTestStatus,
  type McpTransportKind,
} from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";
import { McpRepositoryIcon } from "./McpRepositoryIcon";
import { safeMarketUrl } from "./mcp-market-config";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { AI_SETTINGS_PAGE_SIZE } from "./ai-settings-pagination";
import { commandData, errorMessage } from "./ipc";
import { McpInstallPanel } from "./McpInstallDialog";
import { McpConfigFields } from "./McpConfigFields";
import { pluginTestTone, pluginUpdateValues } from "./mcp-plugin-editor";
import { createMarketRequests, marketQueryOptions, retainMarketQueries } from "./mcp-market-query";
import "./mcp-market.css";
import "./mcp-plugins.css";

const pluginQueryPrefix = ["mcp-plugins"] as const;
const MarketDetailPanels = lazy(() => import("./McpMarketPage").then((module) => ({
  default: module.MarketDetailPanels,
})));
type PluginEditorTab = "overview" | "capabilities" | "versions" | "configuration";

const filterOptions: ReadonlyArray<{ value: McpPluginListFilter; label: string }> = [
  { value: "all", label: "全部插件" },
  { value: "enabled", label: "已启用" },
  { value: "disabled", label: "已停用" },
  { value: "failed", label: "连接异常" },
  { value: "local", label: "本地插件" },
  { value: "remote", label: "远程插件" },
];

const transportLabels: Record<McpTransportKind, string> = {
  streamableHttp: "远程 HTTP",
  legacySse: "旧 SSE",
  stdio: "本地 stdio",
};

const statusLabels: Record<McpPluginTestStatus, string> = {
  untested: "未测试",
  healthy: "连接正常",
  failed: "连接失败",
  authRequired: "需要授权",
};

export function McpPluginsPage() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [searchParams, setSearchParams] = useSearchParams();
  const [ownerId] = useState(() => `mcp-plugins-${crypto.randomUUID()}`);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<McpPluginListFilter>("all");
  const [page, setPage] = useState(1);
  const [busyPluginId, setBusyPluginId] = useState<string | null>(null);
  const busyPluginIdRef = useRef<string | null>(null);
  const [testingPluginId, setTestingPluginId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // Keep the selected plugin in one place: router updates may be deferred.
  // Mirroring it in local state can reopen the dialog while closing navigation commits.
  const detailId = searchParams.get("plugin");
  const [editorTab, setEditorTab] = useState<PluginEditorTab>(
    searchParams.get("plugin") ? "configuration" : "overview",
  );
  const [uninstall, setUninstall] = useState<{
    pluginId: string;
    name: string;
    removesLocalArtifact: boolean;
    confirmationToken: string;
  } | null>(null);

  const [install, setInstall] = useState<"direct" | McpInstallPlan | null>(null);
  const pendingPlans = useQuery({
    queryKey: [...pluginQueryPrefix, "pending"],
    queryFn: () => commandData(commands.listMcpAgentInstallPlans()),
    staleTime: 0,
  });

  const listQuery = useQuery({
    queryKey: [...pluginQueryPrefix, "list", query.trim(), filter, page],
    queryFn: () => commandData(commands.listMcpPlugins({
      query: query.trim() || null,
      filter,
      page,
      pageSize: AI_SETTINGS_PAGE_SIZE,
    })),
  });
  const detailQuery = useQuery({
    queryKey: [...pluginQueryPrefix, "detail", detailId],
    enabled: detailId !== null,
    queryFn: () => {
      if (!detailId) throw new Error("未选择插件");
      return commandData(commands.getMcpPlugin({ pluginId: detailId }));
    },
  });
  const data = listQuery.data;

  useEffect(() => {
    if (data && data.currentPage !== page) setPage(data.currentPage);
  }, [data, page]);
  useEffect(
    () => () => {
      void commands.cancelMcpPluginOperation(ownerId);
    },
    [ownerId],
  );

  const refresh = async (pluginId?: string) => {
    await queryClient.invalidateQueries({ queryKey: pluginQueryPrefix });
    if (pluginId && detailId === pluginId) {
      await queryClient.invalidateQueries({
        queryKey: [...pluginQueryPrefix, "detail", pluginId],
      });
    }
  };

  const withBusy = async (pluginId: string, action: () => Promise<void>) => {
    if (busyPluginIdRef.current) return;
    busyPluginIdRef.current = pluginId;
    setBusyPluginId(pluginId);
    setNotice(null);
    try {
      await action();
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      busyPluginIdRef.current = null;
      setBusyPluginId(null);
    }
  };

  const testPlugin = async (plugin: McpPluginSummary | McpPluginDetail) => {
    if (busyPluginIdRef.current) return;
    setTestingPluginId(plugin.id);
    try {
      await withBusy(plugin.id, async () => {
        const result = await commandData(
          commands.testMcpPluginConnection({ ownerId, pluginId: plugin.id }),
        );
        await refresh(plugin.id);
        if (result.status === "healthy") {
          toast.success(`${plugin.name} 连接正常`, {
            description: result.warning ?? `耗时 ${result.latencyMs} ms`,
          });
        } else {
          toast.warning(`${plugin.name} 测试未通过`, {
            description: result.errorMessage ?? statusLabels[result.status],
          });
        }
      });
    } finally {
      setTestingPluginId(null);
    }
  };

  const setEnabled = (plugin: McpPluginSummary, enabled: boolean) =>
    withBusy(plugin.id, async () => {
      const result = await commandData(
        commands.setMcpPluginEnabled({ ownerId, pluginId: plugin.id, enabled }),
      );
      await refresh(plugin.id);
      if (enabled && !result.enabled) {
        setNotice(result.lastErrorMessage ?? "连接测试未通过，插件仍保持停用。");
      }
    });

  const openEditor = (pluginId: string, tab: PluginEditorTab) => {
    setEditorTab(tab);
    setSearchParams({ plugin: pluginId }, { replace: true });
  };

  const closeDetail = () => {
    if (busyPluginId !== null) {
      void commands.cancelMcpPluginOperation(ownerId);
    }
    setSearchParams({}, { replace: true });
  };

  const previewUninstall = (plugin: McpPluginSummary | McpPluginDetail) =>
    withBusy(plugin.id, async () => {
      const preview = await commandData(
        commands.previewUninstallMcpPlugin({ pluginId: plugin.id }),
      );
      setUninstall(preview);
    });

  const confirmUninstall = async () => {
    if (!uninstall || busyPluginIdRef.current) return;
    const preview = uninstall;
    busyPluginIdRef.current = preview.pluginId;
    setBusyPluginId(preview.pluginId);
    setNotice(null);
    try {
      await commandData(commands.uninstallMcpPlugin({
        ownerId,
        pluginId: preview.pluginId,
        confirmationToken: preview.confirmationToken,
      }));
      setUninstall(null);
      if (detailId === preview.pluginId) closeDetail();
      await refresh();
      showSaveSuccessToast(`${preview.name} 已卸载。`);
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      busyPluginIdRef.current = null;
      setBusyPluginId(null);
    }
  };

  return (
    <section className="ai-settings mcp-plugins" aria-labelledby="mcp-plugins-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="mcp-plugins-heading">插件</h2>
          <p>管理已安装的 MCP 服务。启用是持久选择，服务仅在测试或使用时按需连接。</p>
        </div>
        <Button className="settings-action settings-action--primary" onClick={() => setInstall("direct")}>
          添加 MCP 服务
        </Button>
        <Button
          className="settings-action settings-action--quiet"
          onClick={() => navigate("/settings/ai/mcp-market")}
        >
          <Store size={15} aria-hidden="true" />
          浏览 MCP 市场
        </Button>
      </header>

      {pendingPlans.error && <p className="settings-notice settings-notice--error" role="alert">{errorMessage(pendingPlans.error)}</p>}
      {pendingPlans.data?.map(plan => (
        <Button key={plan.planId} className="settings-action settings-action--quiet" onClick={() => setInstall(plan)}>
          继续安装 {plan.name}
        </Button>
      ))}
      <Dialog.Root open={install !== null} onOpenChange={open => { if (!open) setInstall(null); }}>
        {install && <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content className="dialog-content">
            <Dialog.Title className="sr-only">安装 MCP 服务</Dialog.Title>
            <Dialog.Description className="sr-only">配置本地安装或远程连接</Dialog.Description>
            <McpInstallPanel {...(install === "direct" ? {} : { preparedPlan: install })}
              onInstalled={plugin => { void refresh(plugin.id); }}
              onManage={id => { setInstall(null); openEditor(id, "configuration"); }}
              onClose={() => setInstall(null)} />
          </Dialog.Content>
        </Dialog.Portal>}
      </Dialog.Root>

      {notice && <p className="settings-notice settings-notice--error" role="alert">{notice}</p>}
      <div className="settings-filters mcp-plugins__filters">
        <label className="search-field">
          <Search size={15} aria-hidden="true" />
          <input
            aria-label="搜索已安装插件"
            placeholder="搜索插件名称或服务标识"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setPage(1);
            }}
          />
        </label>
        <Select
          value={filter}
          onValueChange={(value) => {
            setFilter(value as McpPluginListFilter);
            setPage(1);
          }}
        >
          <SelectTrigger aria-label="插件筛选"><SelectValue /></SelectTrigger>
          <SelectContent align="end">
            {filterOptions.map((option) => (
              <SelectItem key={option.value} value={option.value}>{option.label}</SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>

      {listQuery.isLoading && (
        <div className="settings-state" role="status">
          <LoaderCircle className="is-spinning" size={18} />正在读取插件…
        </div>
      )}
      {listQuery.error && (
        <div className="settings-state" role="alert">
          <p>{errorMessage(listQuery.error)}</p>
          <Button className="settings-action settings-action--quiet" onClick={() => void listQuery.refetch()}>
            重试
          </Button>
        </div>
      )}
      {data && data.items.length === 0 && (
        <div className="settings-state mcp-plugins__empty" role="status">
          <Boxes size={28} aria-hidden="true" />
          <h3>{data.totalCount === 0 && !query && filter === "all" ? "还没有安装插件" : "没有符合条件的插件"}</h3>
          <p>{data.totalCount === 0 && !query && filter === "all" ? "添加本地或远程服务，也可以从 MCP 市场选择。" : "请调整搜索词或筛选条件。"}</p>
        </div>
      )}
      {data && data.items.length > 0 && (
        <>
          <div className="settings-table-wrap">
            <table className="settings-table mcp-plugins__table">
              <thead>
                <tr>
                  <th>插件</th>
                  <th>接入方式</th>
                  <th>连通性</th>
                  <th>工具数</th>
                  <th className="mcp-plugins__installed-at">安装时间</th>
                  <th>启用</th>
                  <th className="settings-table__actions-column">操作</th>
                </tr>
              </thead>
              <tbody>
                {data.items.map((plugin) => {
                  const busy = busyPluginId === plugin.id;
                  return (
                    <tr key={plugin.id}>
                      <td className="mcp-plugins__name-cell">
                        <button
                          className="settings-entity-link"
                          type="button"
                          onClick={() => openEditor(plugin.id, "configuration")}
                        >
                          <AiEntityIcon
                            icon={plugin.icon ? { source: "url", value: plugin.icon } : null}
                            kind="provider"
                            size={40}
                          />
                          <span><strong>{plugin.name}</strong><small>{plugin.canonicalName}</small></span>
                        </button>
                      </td>
                      <td>
                        <span className="mcp-plugins__transport">
                          {plugin.transport === "stdio" ? <Boxes size={14} /> : <Cloud size={14} />}
                          {transportLabels[plugin.transport]}
                          {plugin.transport === "legacySse" && <small>兼容</small>}
                        </span>
                      </td>
                      <td><PluginStatus plugin={plugin} /></td>
                      <td>{plugin.toolCount}</td>
                      <td className="mcp-plugins__installed-at">
                        <time
                          className="settings-table__timestamp"
                          dateTime={plugin.installedAt}
                          title={new Date(plugin.installedAt).toLocaleString()}
                        >
                          {new Date(plugin.installedAt).toLocaleString()}
                        </time>
                      </td>
                      <td>
                        <Switch
                          aria-label={`${plugin.enabled ? "停用" : "启用"} ${plugin.name}`}
                          checked={plugin.enabled}
                          disabled={busyPluginId !== null}
                          onCheckedChange={(checked) => void setEnabled(plugin, checked)}
                        />
                      </td>
                      <td className="settings-table__actions-column">
                        <div className="row-actions">
                          <Button
                            aria-label={`测试 ${plugin.name}`}
                            className="settings-action settings-action--quiet settings-action--icon"
                            disabled={busyPluginId !== null}
                            size="small"
                            title={busy ? "测试中…" : "测试连接"}
                            onClick={() => void testPlugin(plugin)}
                          >{busy ? <LoaderCircle className="is-spinning" size={14} /> : <TestTube2 size={14} />}</Button>
                          <Button
                            aria-label={`编辑 ${plugin.name}`}
                            className="settings-action settings-action--edit settings-action--icon"
                            disabled={busyPluginId !== null}
                            size="small"
                            title="编辑"
                            onClick={() => openEditor(plugin.id, "configuration")}
                          ><Pencil size={14} /></Button>
                          <Button
                            aria-label={`卸载 ${plugin.name}`}
                            className="settings-action settings-action--delete settings-action--icon"
                            disabled={busyPluginId !== null}
                            size="small"
                            title="卸载"
                            onClick={() => void previewUninstall(plugin)}
                          ><Trash2 size={14} /></Button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <AiSettingsPagination
            ariaLabel="MCP 插件分页"
            currentPage={data.currentPage}
            total={data.totalCount}
            onCurrentPageChange={setPage}
          />
        </>
      )}

      <PluginEditorDialog
        activeTab={editorTab}
        busy={busyPluginId === detailId}
        detail={detailQuery.data ?? null}
        error={detailQuery.error ? errorMessage(detailQuery.error) : null}
        loading={detailQuery.isLoading}
        open={detailId !== null}
        ownerId={ownerId}
        onAuthorize={(plugin) => void withBusy(plugin.id, async () => {
          const authorized = await commandData(commands.authorizeMcpPlugin({ ownerId, pluginId: plugin.id }));
          await refresh(plugin.id);
          if (authorized.testStatus === "healthy") toast.success("授权完成，连接正常");
        })}
        onClose={closeDetail}
        onRetry={() => void detailQuery.refetch()}
        onSaved={async (plugin) => {
          queryClient.setQueryData([...pluginQueryPrefix, "detail", plugin.id], plugin);
          await refresh(plugin.id);
          showSaveSuccessToast(`${plugin.name} 配置已保存。`);
        }}
        onTabChange={setEditorTab}
        onTest={(plugin) => void testPlugin(plugin)}
        onUninstall={(plugin) => void previewUninstall(plugin)}
        testing={testingPluginId === detailId}
      />
      <AlertDialog.Root open={uninstall !== null} onOpenChange={(open) => !open && setUninstall(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small">
            <AlertDialog.Title>卸载 MCP 插件</AlertDialog.Title>
            <AlertDialog.Description>
              将删除“{uninstall?.name}”的配置与安全凭据
              {uninstall?.removesLocalArtifact ? "，并清理其独占安装文件" : ""}。此操作无法撤销。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="el-button settings-action settings-action--quiet" disabled={busyPluginId !== null}>
                取消
              </AlertDialog.Cancel>
              <AlertDialog.Action
                className="el-button settings-action settings-action--delete"
                disabled={busyPluginId !== null}
                onClick={(event) => {
                  event.preventDefault();
                  void confirmUninstall();
                }}
              >
                {busyPluginId && <LoaderCircle className="is-spinning" size={14} />}
                确认卸载
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}

function PluginStatus({ plugin }: { plugin: McpPluginSummary }) {
  return (
    <span className={`mcp-plugin-status is-${plugin.testStatus}`}>
      <span>{statusLabels[plugin.testStatus]}</span>
      {plugin.lastTestedAt && (
        <small title={new Date(plugin.lastTestedAt).toLocaleString()}>
          {formatRelativeTime(plugin.lastTestedAt)}
          {plugin.lastLatencyMs !== null ? ` · ${plugin.lastLatencyMs} ms` : ""}
        </small>
      )}
    </span>
  );
}

function PluginEditorDialog({
  activeTab,
  busy,
  detail,
  error,
  loading,
  open,
  ownerId,
  onAuthorize,
  onClose,
  onRetry,
  onSaved,
  onTabChange,
  onTest,
  onUninstall,
  testing,
}: {
  activeTab: PluginEditorTab;
  busy: boolean;
  detail: McpPluginDetail | null;
  error: string | null;
  loading: boolean;
  open: boolean;
  ownerId: string;
  onAuthorize: (plugin: McpPluginDetail) => void;
  onClose: () => void;
  onRetry: () => void;
  onSaved: (plugin: McpPluginDetail) => Promise<void>;
  onTabChange: (tab: PluginEditorTab) => void;
  onTest: (plugin: McpPluginDetail) => void;
  onUninstall: (plugin: McpPluginDetail) => void;
  testing: boolean;
}) {
  const [values, setValues] = useState<Record<string, string>>({});
  const [submitting, setSubmitting] = useState(false);
  const submittingRef = useRef(false);
  const [submitError, setSubmitError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setValues(detail?.values ?? {});
    setSubmitError(null);
  }, [detail?.id, open]);

  const activeBusy = busy || submitting;
  const repositoryUrl = safeMarketUrl(detail?.repositoryUrl);
  const close = (next: boolean) => {
    if (!next && (activeBusy || submittingRef.current)) {
      void commands.cancelMcpPluginOperation(ownerId);
    }
    if (!next) onClose();
  };

  const submit = async (event?: FormEvent<HTMLFormElement>) => {
    event?.preventDefault();
    if (!detail || activeBusy || submittingRef.current) return;
    submittingRef.current = true;
    setSubmitting(true);
    setSubmitError(null);
    try {
      const updated = await commandData(commands.updateMcpPlugin({
        ownerId,
        pluginId: detail.id,
        values: pluginUpdateValues(detail, values),
      }));
      setValues(updated.values);
      await onSaved(updated);
    } catch (failure) {
      setSubmitError(errorMessage(failure));
      onTabChange("configuration");
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  };

  return (
    <Dialog.Root open={open} onOpenChange={close}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content
          aria-busy={loading || activeBusy}
          className="dialog-content mcp-market-detail mcp-plugin-editor"
        >
          {loading && !detail && (
            <div className="settings-state" role="status">
              <Dialog.Title className="sr-only">编辑 MCP 插件</Dialog.Title>
              <Dialog.Description className="sr-only">正在读取插件详情。</Dialog.Description>
              <LoaderCircle className="is-spinning" size={18} aria-hidden="true" />
              正在读取详情…
            </div>
          )}
          {error && (
            <div className="mcp-market-detail__error" role="alert">
              <Dialog.Title>编辑 MCP 插件</Dialog.Title>
              <Dialog.Description>无法读取已安装插件的信息。</Dialog.Description>
              <p className="settings-notice settings-notice--error">{error}</p>
              <Button className="settings-action settings-action--quiet" onClick={onRetry}>重试</Button>
            </div>
          )}
          {detail && !error && (
            <div className="mcp-plugin-editor__layout">
              <div className="mcp-market-detail__content">
                <header className="mcp-market-detail__summary">
                  <div className="mcp-market-detail__hero">
                    <AiEntityIcon
                      icon={detail.icon ? { source: "url", value: detail.icon } : null}
                      kind="provider"
                      size={64}
                    />
                    <div className="mcp-market-detail__identity">
                      <div className="mcp-market-detail__title-row">
                        <Dialog.Title title={detail.name}>{detail.name}</Dialog.Title>
                        <span className="mcp-market-detail__tool-count" title="工具数量" aria-label={`工具：${detail.toolCount}`}>
                          <Hammer size={15} aria-hidden="true" />
                          {detail.toolCount}
                        </span>
                      </div>
                      <Dialog.Description className="mcp-market-detail__hero-meta">
                        <span className="mcp-market-detail__version" title="已安装版本">
                          {detail.version}
                        </span>
                        <span className="mcp-market-detail__author">{detail.canonicalName}</span>
                      </Dialog.Description>
                    </div>
                  </div>
                  <div className="mcp-market-detail__facts" aria-label="插件摘要">
                    <span className="mcp-market-detail__fact mcp-market-detail__fact--category">
                      <Store size={14} aria-hidden="true" />
                      {detail.source === "officialRegistry"
                        ? "Official Registry"
                        : detail.source === "curated"
                          ? "应用兼容清单"
                          : detail.source === "direct" ? "直接配置" : "LobeHub 受限清单"}
                    </span>
                    <span className="mcp-market-detail__fact">
                      {detail.transport === "stdio"
                        ? <Boxes size={14} aria-hidden="true" />
                        : <Cloud size={14} aria-hidden="true" />}
                      {transportLabels[detail.transport]}
                    </span>
                    <span className="mcp-market-detail__fact" title="安装方式">
                      <Package size={14} aria-hidden="true" />
                      <span className="sr-only">安装方式：</span>{detail.installKind.toUpperCase()}
                    </span>
                    <span className="mcp-market-detail__fact">
                      <CalendarPlus size={14} aria-hidden="true" />
                      安装于 <time dateTime={detail.installedAt}>{new Date(detail.installedAt).toLocaleString()}</time>
                    </span>
                    <span className="mcp-market-detail__fact">
                      <Clock3 size={14} aria-hidden="true" />
                      更新于 <time dateTime={detail.updatedAt}>{new Date(detail.updatedAt).toLocaleString()}</time>
                    </span>
                    {repositoryUrl && (
                      <a
                        className="mcp-plugin-editor__repository-link"
                        href={repositoryUrl}
                        aria-label={`在默认浏览器打开 ${detail.name} 的 GitHub 仓库`}
                        onClick={(event) => {
                          event.preventDefault();
                          void commandData(commands.openMcpMarketRepository(repositoryUrl)).catch((error: unknown) => {
                            toast.error("无法打开 GitHub 仓库", { description: errorMessage(error) });
                          });
                        }}
                      >
                        <McpRepositoryIcon />
                      </a>
                    )}
                  </div>
                </header>

                <Tabs.Root
                  className="mcp-market-detail__tabs"
                  value={activeTab}
                  onValueChange={(value) => onTabChange(value as PluginEditorTab)}
                >
                  <Tabs.List className="mcp-market-detail__tab-list" aria-label="MCP 插件详情与配置">
                    <Tabs.Trigger className="mcp-market-detail__tab" value="overview">
                      <BookOpenText size={15} aria-hidden="true" />
                      概览
                    </Tabs.Trigger>
                    <Tabs.Trigger className="mcp-market-detail__tab" value="capabilities">
                      <ListChecks size={15} aria-hidden="true" />
                      服务器特性
                    </Tabs.Trigger>
                    <Tabs.Trigger className="mcp-market-detail__tab" value="versions">
                      <History size={15} aria-hidden="true" />
                      版本信息
                    </Tabs.Trigger>
                    <Tabs.Trigger className="mcp-market-detail__tab" value="configuration">
                      <Settings2 size={15} aria-hidden="true" />
                      配置
                    </Tabs.Trigger>
                  </Tabs.List>

                  {open && (!detail.marketDetailIdentifier ? <>
                    <PluginDetailTabPanel value="overview"><p>{detail.description || detail.canonicalName}</p></PluginDetailTabPanel>
                    <PluginDetailTabPanel value="capabilities">
                      {([
                        ["工具", detail.capabilities.tools], ["提示词", detail.capabilities.prompts],
                        ["资源", detail.capabilities.resources], ["资源模板", detail.capabilities.resourceTemplates],
                      ] as const).map(([label, items]) => items?.length ? (
                        <section key={label}><h4>{label}</h4><ul>
                          {items.map((item, index) => <li key={index}>{item.name}</li>)}
                        </ul></section>
                      ) : null)}
                      {detail.toolCount + detail.promptCount + detail.resourceCount + detail.resourceTemplateCount === 0 && <p>尚未发现服务器能力。</p>}
                    </PluginDetailTabPanel>
                    <PluginDetailTabPanel value="versions"><p>已安装版本 {detail.version}</p></PluginDetailTabPanel>
                  </> : <PluginMarketPanels identifier={detail.marketDetailIdentifier} />)}

                  <PluginDetailTabPanel value="configuration">
                    <form
                      className="settings-form-grid mcp-plugin-editor__config-form"
                      noValidate
                      onSubmit={(event) => void submit(event)}
                    >
                      {detail.oauthSupported && (
                        <div className="mcp-plugin-editor__oauth settings-form-grid__wide">
                          <div>
                            <strong>OAuth 凭据</strong>
                            <small>{detail.oauthConfigured ? "已授权，可按需重新授权。" : "尚未授权。"}</small>
                          </div>
                          <Button
                            className="settings-action settings-action--quiet"
                            disabled={activeBusy}
                            nativeType="button"
                            onClick={() => onAuthorize(detail)}
                          >
                            {detail.oauthConfigured ? "重新授权" : "登录并授权"}
                          </Button>
                        </div>
                      )}
                      <McpConfigFields
                        disabled={activeBusy}
                        fields={detail.fields}
                        idPrefix="mcp-edit"
                        ownerId={ownerId}
                        secretConfigured={detail.secretConfigured}
                        secretPreviews={detail.secretPreviews}
                        values={values}
                        onChange={(id, value) =>
                          setValues((current) => ({ ...current, [id]: value }))}
                      />
                      {detail.fields.length === 0 && !detail.oauthSupported && (
                        <p className="mcp-market-detail__empty settings-form-grid__wide">
                          此插件没有可编辑的配置项。
                        </p>
                      )}
                      {submitError && (
                        <p className="form-error settings-form-grid__wide" role="alert">{submitError}</p>
                      )}
                    </form>
                  </PluginDetailTabPanel>
                </Tabs.Root>
              </div>
            </div>
          )}
          <div className="dialog-actions mcp-plugin-editor__actions">
            {detail && <RecentPluginTest plugin={detail} testing={testing} />}
            {detail && (
              <Button
                className="settings-action settings-action--quiet"
                disabled={activeBusy}
                onClick={() => onTest(detail)}
              >
                {testing ? "测试中…" : "测试连接"}
              </Button>
            )}
            {detail && (
              <Button
                className="settings-action settings-action--primary"
                disabled={activeBusy}
                onClick={() => void submit()}
              >
                {submitting ? "保存中…" : "保存"}
              </Button>
            )}
            {detail && (
              <Button
                className="settings-action settings-action--delete"
                disabled={activeBusy}
                onClick={() => onUninstall(detail)}
              >
                卸载
              </Button>
            )}
          </div>
          <Dialog.Close
            aria-label="关闭"
            className="settings-dialog-close mcp-plugin-editor__close"
            title="关闭"
          >
            <X size={16} />
          </Dialog.Close>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function PluginDetailTabPanel({ value, children }: { value: string; children: ReactNode }) {
  return (
    <Tabs.Content className="mcp-market-detail__tab-content" value={value}>
      <ScrollArea.Root className="mcp-market-detail__tab-scroll">
        <ScrollArea.Viewport className="mcp-market-detail__viewport">
          <div className="mcp-market-detail__tab-panel">{children}</div>
        </ScrollArea.Viewport>
        <ScrollArea.Scrollbar orientation="vertical" className="mcp-market__scrollbar">
          <ScrollArea.Thumb className="mcp-market__scroll-thumb" />
        </ScrollArea.Scrollbar>
      </ScrollArea.Root>
    </Tabs.Content>
  );
}

function RecentPluginTest({ plugin, testing }: { plugin: McpPluginSummary; testing: boolean }) {
  if (testing) {
    return <span className="mcp-plugin-editor__last-test is-testing" role="status">正在测试连接…</span>;
  }
  if (plugin.testStatus === "untested" || !plugin.lastTestedAt) {
    return <span className="mcp-plugin-editor__last-test is-untested">暂未测试</span>;
  }
  const tone = pluginTestTone(plugin.testStatus, plugin.lastLatencyMs);
  const result = plugin.testStatus === "healthy" ? "最近测试成功" : "最近测试失败";
  const latency = plugin.lastLatencyMs === null ? "" : ` · ${plugin.lastLatencyMs}ms`;
  return (
    <span
      className={`mcp-plugin-editor__last-test is-${tone}`}
      title={new Date(plugin.lastTestedAt).toLocaleString()}
    >
      {result}{latency} · {formatRelativeTime(plugin.lastTestedAt)}
    </span>
  );
}

function PluginMarketPanels({ identifier }: { identifier: string }) {
  const [requests] = useState(createMarketRequests);
  const queryClient = useQueryClient();
  useEffect(() => retainMarketQueries(queryClient), [queryClient]);
  const marketQuery = useQuery({
    ...marketQueryOptions,
    queryKey: ["mcp-market", "detail", identifier],
    queryFn: ({ signal }) => requests.run(signal, (ownerId) =>
      commands.viewMcpMarketService({ ownerId, identifier })),
  });
  const pending = (
    <>
      {(["overview", "capabilities", "versions"] as const).map((tab) => (
        <PluginDetailTabPanel key={tab} value={tab}>
          {marketQuery.error ? (
            <div role="alert">
              <p className="settings-notice settings-notice--error">{errorMessage(marketQuery.error)}</p>
              <Button className="settings-action settings-action--quiet" disabled={marketQuery.isFetching} onClick={() => void marketQuery.refetch()}>重试</Button>
            </div>
          ) : <p role="status">正在读取市场服务详情…</p>}
        </PluginDetailTabPanel>
      ))}
    </>
  );
  return marketQuery.data ? (
    <Suspense fallback={pending}>
      <MarketDetailPanels detail={marketQuery.data} />
    </Suspense>
  ) : pending;
}

function formatRelativeTime(value: string) {
  const milliseconds = Date.now() - new Date(value).getTime();
  if (!Number.isFinite(milliseconds)) return "未知时间";
  const minutes = Math.max(0, Math.round(milliseconds / 60_000));
  if (minutes < 1) return "刚刚";
  if (minutes < 60) return `${minutes} 分钟前`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} 小时前`;
  return `${Math.round(hours / 24)} 天前`;
}
