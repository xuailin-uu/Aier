import {
  readPageMetadata, runWorkspaceOperation, usePageMetadata, usePageValue, useSettingsResidency, useWorkspaceLease, useWorkspaceVisible,
} from "../../lib/workspace-resources";
import { SearchField } from "../../components/ui/SearchField";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import { useSettingsOperation } from "../../lib/settings-operation";
import { InstalledSkillsPanel } from "./InstalledSkillsPanel";
import { lazy, Suspense, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { trimPageResults } from "../../lib/page-query-cache";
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
  Package,
  Settings2,
  Store,
  TestTube2,
  Trash2,
} from "lucide-react";
import { AlertDialog, Dialog, ScrollArea } from "radix-ui";
import { useNavigate, useSearchParams } from "react-router-dom";
import { toast } from "sonner";

import {
  ElementButton as Button,
  SettingsEntry,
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
import { AiEntityIcon, serviceBrand } from "./AiEntityIcon";
import { McpRepositoryIcon } from "./McpRepositoryIcon";
import { safeMarketUrl } from "./mcp-market-config";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { AI_SETTINGS_PAGE_SIZE } from "./ai-settings-pagination";
import { commandData, errorMessage } from "./ipc";
import { McpInstallPanel, useDetachedInstall } from "./McpInstallDialog";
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

const path = "/settings/ai/plugins";

export function McpPluginsPage() {
  const visible = useWorkspaceVisible();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [searchParams, setSearchParams] = useSearchParams();
  const [ownerId] = useState(() => `mcp-plugins-${crypto.randomUUID()}`);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = usePageValue<McpPluginListFilter>(path, "filter", "all");
  const [page, setPage] = usePageValue(path, "page", 1);
  const [localBusyId, setBusyPluginId] = useState<string | null>(null);
  const busyPluginIdRef = useRef<string | null>(null);
  // Keep the selected plugin in one place: router updates may be deferred.
  // Mirroring it in local state can reopen the dialog while closing navigation commits.
  const [restoredPlugin, setRestoredPlugin] = useState(() => readPageMetadata<string | null>(path, "detail", null));
  const detailId = searchParams.get("plugin") ?? restoredPlugin;
  usePageMetadata(path, "detail", detailId);
  const [skills, setSkills] = usePageValue(path, "skills", searchParams.get("tab") === "skills");
  const showSkills = !detailId && (skills || searchParams.get("tab") === "skills");
  const [editorTab, setEditorTab] = usePageValue<PluginEditorTab>(path, "editorTab",
    searchParams.get("plugin") ? "configuration" : "overview",
  );
  const [uninstall, setUninstall] = useState<{
    pluginId: string;
    name: string;
    removesLocalArtifact: boolean;
    confirmationToken: string;
  } | null>(null);

  const [install, setInstall] = useState<"direct" | McpInstallPlan | null>(null);
  useDetachedInstall(install !== null);
  useSettingsResidency(path, localBusyId ? "pending" :
    uninstall ? "dirty" : "clean");
  useWorkspaceLease(path, query !== "", "dirty");
  const pendingPlans = useQuery({
    queryKey: [...pluginQueryPrefix, "pending"],
    enabled: visible && !showSkills,
    gcTime: 0,
    queryFn: () => commandData(commands.listMcpAgentInstallPlans()),
    staleTime: 0,
  });

  const listQuery = useQuery({
    queryKey: [...pluginQueryPrefix, "list", query.trim(), filter, page],
    enabled: visible && !showSkills,
    gcTime: query.trim() ? 0 : 60_000,
    queryFn: ({ client }) => {
      trimPageResults(client, [...pluginQueryPrefix, "list"]);
      return commandData(commands.listMcpPlugins({
        query: query.trim() || null,
        filter,
        page,
        pageSize: AI_SETTINGS_PAGE_SIZE,
      }));
    },
  });
  const detailQuery = useQuery({
    queryKey: [...pluginQueryPrefix, "detail", detailId],
    enabled: visible && detailId !== null,
    gcTime: 0,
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
      if (busyPluginIdRef.current) void commands.cancelMcpPluginOperation(ownerId);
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
    try {
      await action();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busyPluginIdRef.current = null;
      setBusyPluginId(null);
    }
  };

  const probe = useSettingsOperation(path, ["mcpTest"], ({ result, error }, owner) => {
    void refresh(owner.subject ?? undefined);
    if (error) { toast.error(error.message); return; }
    if (result?.kind !== "mcpTest") return;
    const plugin = data?.items.find(item => item.id === owner.subject);
    const name = plugin?.name ?? "MCP 服务";
    const value = result.value;
    if (value.status === "healthy") {
      toast.success(`${name} 连接正常`, { description: value.warning ?? `耗时 ${value.latencyMs} ms` });
    } else {
      toast.warning(`${name} 测试未通过`, { description: value.errorMessage ?? statusLabels[value.status] });
    }
  });
  const testingPluginId = probe.pending ? probe.entry?.subject ?? null : null;
  const busyPluginId = localBusyId ?? testingPluginId;
  const testPlugin = async (plugin: McpPluginSummary | McpPluginDetail) => {
    if (busyPluginIdRef.current || probe.pending) return;
    await probe.start({
      kind: "mcpTest",
      request: { ownerId: `mcp-test-${crypto.randomUUID()}`, pluginId: plugin.id },
    }, plugin.id);
  };

  const setEnabled = (plugin: McpPluginSummary, enabled: boolean) =>
    withBusy(plugin.id, async () => {
      const result = await commandData(
        commands.setMcpPluginEnabled({ ownerId, pluginId: plugin.id, enabled }),
      );
      await refresh(plugin.id);
      if (enabled && !result.enabled) {
        toast.error(result.lastErrorMessage ?? "连接测试未通过，插件仍保持停用。");
      }
    });

  const openEditor = (pluginId: string, tab: PluginEditorTab) => {
    setRestoredPlugin(null);
    setEditorTab(tab);
    setSearchParams({ plugin: pluginId }, { replace: true });
  };

  const closeDetail = () => {
    setRestoredPlugin(null);
    if (localBusyId !== null) {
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
      toast.error(errorMessage(error));
    } finally {
      busyPluginIdRef.current = null;
      setBusyPluginId(null);
    }
  };

  const services = (
    <>
      {pendingPlans.error && (
        <p className="settings-notice settings-notice--error" role="alert">
          {errorMessage(pendingPlans.error)}
        </p>
      )}
      {pendingPlans.data?.map((plan) => (
        <Button
          key={plan.planId}
          className="settings-action settings-action--quiet"
          onClick={() => setInstall(plan)}
        >
          继续安装 {plan.name}
        </Button>
      ))}
      <Dialog.Root
        open={install !== null}
        onOpenChange={(open) => {
          if (!open) setInstall(null);
        }}
      >
        {install && (
          <Dialog.Portal>
            <Dialog.Overlay className="dialog-overlay" />
            <Dialog.Content className="dialog-content mcp-standalone">
              <Dialog.Title className="sr-only">安装 MCP 服务</Dialog.Title>
              <Dialog.Description className="sr-only">配置本地安装或远程连接</Dialog.Description>
              <McpInstallPanel
                {...(install === "direct" ? {} : { preparedPlan: install })}
                onInstalled={(plugin) => {
                  void refresh(plugin.id);
                  if (!plugin.enabled) openEditor(plugin.id, "configuration");
                }}
                onManage={(id) => {
                  setInstall(null);
                  openEditor(id, "configuration");
                }}
                onClose={() => setInstall(null)}
              />
            </Dialog.Content>
          </Dialog.Portal>
        )}
      </Dialog.Root>

      <div className="settings-filters mcp-plugins__filters">
        <SearchField
          aria-label="搜索已安装插件"
          placeholder="搜索插件名称或服务标识"
          value={query}
          onValueChange={value => {
            setQuery(value);
            setPage(1);
          }}
        />
        <Select
          value={filter}
          onValueChange={(value) => {
            setFilter(value as McpPluginListFilter);
            setPage(1);
          }}
        >
          <SelectTrigger aria-label="插件筛选">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {filterOptions.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>

      {listQuery.isLoading && (
        <div className="settings-state" role="status">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取插件…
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
        <div className="empty-panel settings-empty" role="status">
          <Boxes size={28} aria-hidden="true" />
          <h3>
            {data.totalCount === 0 && !query && filter === "all" ? "还没有安装 MCP 服务" : "没有符合条件的 MCP 服务"}
          </h3>
          <p>
            {data.totalCount === 0 && !query && filter === "all"
              ? "添加本地或远程服务，也可以从 MCP 市场选择。"
              : "请调整搜索词或筛选条件。"}
          </p>
        </div>
      )}
      {data && data.items.length > 0 && (
        <>
          {data.items.map((plugin) => (
            <SettingsEntry
              key={plugin.id}
              name={plugin.name}
              icon={
                <AiEntityIcon
                  icon={plugin.icon ? { source: "url", value: plugin.icon } : null}
                  fallbackBrand={serviceBrand(plugin.name, true)}
                  kind="provider"
                  size={24}
                />
              }
              detail={
                <span title={plugin.canonicalName}>
                  {transportLabels[plugin.transport]} · {plugin.toolCount} 个工具 ·
                  <time dateTime={plugin.installedAt} title={new Date(plugin.installedAt).toLocaleString()}>
                    {" " + new Date(plugin.installedAt).toLocaleDateString()} 安装
                  </time>
                </span>
              }
              disabled={busyPluginId !== null}
              onEdit={() => openEditor(plugin.id, "configuration")}
              actions={[
                { label: "查看详情", icon: Boxes, run: () => openEditor(plugin.id, "overview") },
                { label: "测试连接", icon: TestTube2, run: () => void testPlugin(plugin) },
                { label: "卸载", icon: Trash2, destructive: true, run: () => void previewUninstall(plugin) },
              ]}
            >
              {busyPluginId === plugin.id ? (
                <LoaderCircle className="is-spinning" size={15} />
              ) : (
                <PluginStatus plugin={plugin} />
              )}
              <Switch
                aria-label={`${plugin.enabled ? "停用" : "启用"} ${plugin.name}`}
                checked={plugin.enabled}
                disabled={busyPluginId !== null}
                onCheckedChange={(checked) => void setEnabled(plugin, checked)}
              />
            </SettingsEntry>
          ))}
          <AiSettingsPagination
            ariaLabel="MCP 插件分页"
            currentPage={data.currentPage}
            total={data.totalCount}
            onCurrentPageChange={setPage}
          />
        </>
      )}
    </>
  );

  return (
    <section className="ai-settings mcp-plugins" aria-labelledby="mcp-plugins-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="mcp-plugins-heading">插件</h2>
          <p>管理 MCP 服务，查看本机与项目中已安装的技能。</p>
        </div>
        {!showSkills && (
          <Button className="settings-action settings-action--primary" onClick={() => setInstall("direct")}>
            添加 MCP 服务
          </Button>
        )}
        <Button
          className="settings-action settings-action--quiet"
          disabled={!!busyPluginId || !!testingPluginId}
          onClick={() => navigate("/settings/ai/mcp-market", { state: { fromSkills: showSkills } })}
        >
          <Store size={15} aria-hidden="true" />
          浏览 MCP 市场
        </Button>
      </header>
      <Tabs.Root
        value={showSkills ? "skills" : "mcp"}
        onValueChange={(tab) => {
          setSkills(tab === "skills");
          setSearchParams(tab === "skills" ? { tab } : {}, { replace: true });
        }}
      >
        <Tabs.List aria-label="插件类型" className="settings-inline-tabs">
          <Tabs.Trigger value="mcp">MCP</Tabs.Trigger>
          <Tabs.Trigger value="skills">已安装的 Skills</Tabs.Trigger>
        </Tabs.List>
        <Tabs.Content value="skills" className="settings-inline-panel">
          <InstalledSkillsPanel />
        </Tabs.Content>
        <Tabs.Content value="mcp" className="settings-inline-panel">
          {services}
        </Tabs.Content>
      </Tabs.Root>

      <PluginEditorDialog
        activeTab={editorTab}
        busy={busyPluginId === detailId}
        detail={detailQuery.data ?? null}
        error={detailQuery.error ? errorMessage(detailQuery.error) : null}
        loading={detailQuery.isLoading}
        open={detailId !== null}
        ownerId={ownerId}
        onAuthorized={async (plugin) => {
          queryClient.setQueryData([...pluginQueryPrefix, "detail", plugin.id], plugin);
          await refresh(plugin.id);
          toast.success(plugin.enabled ? "授权完成，连接正常" : "授权完成，连接正常，可启用服务");
        }}
        onEnable={(plugin) => void setEnabled(plugin, true)}
        onClose={closeDetail}
        onRetry={() => void detailQuery.refetch()}
        onSaved={async (plugin) => {
          queryClient.setQueryData([...pluginQueryPrefix, "detail", plugin.id], plugin);
          await refresh(plugin.id);
          showSaveSuccessToast(`${plugin.name} 配置已保存。`);
        }}
        onTabChange={setEditorTab}
        onTest={(plugin) => void testPlugin(plugin)}
        testing={testingPluginId === detailId}
      />
      <AlertDialog.Root open={uninstall !== null} onOpenChange={(open) => !open && setUninstall(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small settings-confirm">
            <AlertDialog.Title>卸载 MCP 插件</AlertDialog.Title>
            <AlertDialog.Description>
              将删除“{uninstall?.name}”的配置与安全凭据
              {uninstall?.removesLocalArtifact ? "，并清理其独占安装文件" : ""}。此操作无法撤销。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel
                className="el-button settings-action settings-action--quiet"
                disabled={busyPluginId !== null}
              >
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
  onAuthorized,
  onEnable,
  onClose,
  onRetry,
  onSaved,
  onTabChange,
  onTest,
  testing,
}: {
  activeTab: PluginEditorTab;
  busy: boolean;
  detail: McpPluginDetail | null;
  error: string | null;
  loading: boolean;
  open: boolean;
  ownerId: string;
  onAuthorized: (plugin: McpPluginDetail) => Promise<void>;
  onEnable: (plugin: McpPluginDetail) => void;
  onClose: () => void;
  onRetry: () => void;
  onSaved: (plugin: McpPluginDetail) => Promise<void>;
  onTabChange: (tab: PluginEditorTab) => void;
  onTest: (plugin: McpPluginDetail) => void;
  testing: boolean;
}) {
  const [values, setValues] = useState<Record<string, string>>({});
  const [submitting, setSubmitting] = useState(false);
  const submittingRef = useRef(false);

  useEffect(() => {
    setValues(open ? detail?.values ?? {} : {});
  }, [detail?.id, open]);

  const [clientId, setClientId] = useState("");
  const [loginError, setLoginError] = useState<string | null>(null);
  const login = useSettingsOperation(path, ["mcpLogin"], ({ result, error }, owner) => {
    if (error) {
      if (detail?.id === owner.subject) setLoginError(error.message);
      else toast.error(error.message);
      return;
    }
    if (result?.kind !== "mcpLogin" || result.value !== owner.subject) return;
    void runWorkspaceOperation(path, async () => {
      const authorized = await commandData(commands.getMcpPlugin({ pluginId: result.value }));
      await onAuthorized(authorized);
    }).catch(reason => toast.error(errorMessage(reason)));
  });
  const authorizing = login.pending && login.entry?.subject === detail?.id;
  const activeBusy = busy || submitting || login.pending;
  const changed = !!clientId || (!!detail && Object.keys(values).some(id => values[id] !== detail.values[id]));
  useSettingsResidency(path, submitting ? "pending" : open && changed ? "dirty" : null, changed);
  const link = authorizing && login.value?.progress?.kind === "loginLink" ? login.value.progress.value : null;
  useEffect(() => {
    setLoginError(null);
    setClientId("");
  }, [detail?.id, open]);

  const copyLoginLink = async (url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      toast.success("登录链接已复制，请勿分享");
    } catch {
      setLoginError("无法复制登录链接，请检查剪贴板权限。");
    }
  };
  const cancelLogin = () => {
    setLoginError(null);
    void login.cancel();
  };
  const authorize = async (plugin: McpPluginDetail) => {
    if (activeBusy) return;
    setLoginError(null);
    await login.start({
      kind: "mcpLogin",
      request: { ownerId: `mcp-login-${crypto.randomUUID()}`, pluginId: plugin.id, clientId: clientId.trim() || null },
    }, plugin.id);
  };
  const repositoryUrl = safeMarketUrl(detail?.repositoryUrl);
  const close = (next: boolean) => {
    if (!next && (submitting || submittingRef.current)) {
      void commands.cancelMcpPluginOperation(ownerId);
    }
    if (!next) onClose();
  };

  const submit = async (event?: FormEvent<HTMLFormElement>) => {
    event?.preventDefault();
    if (!detail || activeBusy || submittingRef.current) return;
    submittingRef.current = true;
    setSubmitting(true);
    setLoginError(null);
    try {
      const updated = await runWorkspaceOperation(path, () => commandData(commands.updateMcpPlugin({
        ownerId,
        pluginId: detail.id,
        values: pluginUpdateValues(detail, values),
      })));
      setValues(updated.values);
      await onSaved(updated);
    } catch (failure) {
      toast.error(errorMessage(failure));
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
                      fallbackBrand={serviceBrand(detail.name, true)}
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
                      {detail.testStatus !== "healthy" && !authorizing && (
                        <p className="mcp-install-dialog__oauth settings-form-grid__wide">
                          {detail.lastErrorMessage ?? (detail.transport === "stdio"
                            ? "请检查本地运行环境、目录和密钥。"
                            : "请核对服务地址、账号权限和请求头。")}
                        </p>
                      )}
                      {detail.oauthSupported && detail.transport !== "stdio" && (
                        <div className="mcp-plugin-editor__oauth settings-form-grid__wide">
                          <div>
                            <strong>浏览器授权 · OAuth</strong>
                            <small role="status">
                              {authorizing && !link ? "正在查找登录服务…"
                                : link ? (link.opened ? "请在系统浏览器完成登录，返回后会自动验证连接。" : "系统浏览器未能打开。请重试或复制登录链接到本机浏览器，保持此窗口打开。")
                                : detail.oauthConfigured ? "已授权，可重新登录。" : "仅适用于支持 OAuth 的服务。使用访问令牌或 API Key 时，请按服务商说明填写凭据。"}
                            </small>
                            {!authorizing && (
                              <label className="field-label">
                                <span className="field-label__text">公开客户端 ID（仅预注册时填写）</span>
                                <input className="settings-field-control" autoComplete="off" maxLength={8192} disabled={activeBusy}
                                  value={clientId} onKeyDown={event => {
                                    if (event.key === "Enter") {
                                      event.preventDefault();
                                      void authorize(detail);
                                    }
                                  }}
                                  onChange={event => setClientId(event.target.value)} placeholder="留空自动注册，请勿填写密钥" />
                              </label>
                            )}
                            {link && (
                              <>
                                <small>登录网站 · {new URL(link.url).hostname}</small>
                                <Button className="settings-action settings-action--quiet" nativeType="button"
                                  onClick={() => void commandData(commands.openAiMessageLink(link.url))
                                    .catch((failure: unknown) => setLoginError(errorMessage(failure)))}>
                                  重新打开浏览器
                                </Button>
                                <Button className="settings-action settings-action--quiet" nativeType="button"
                                  onClick={() => void copyLoginLink(link.url)}>
                                  复制登录链接
                                </Button>
                              </>
                            )}
                            {loginError && <p role="alert" className="form-error">{loginError}</p>}
                          </div>
                          <Button className="settings-action settings-action--quiet" disabled={!authorizing && activeBusy}
                            nativeType="button" onClick={() => authorizing ? cancelLogin() : void authorize(detail)}>
                            {authorizing ? "取消授权" : detail.oauthConfigured ? "重新授权" : "登录并授权"}
                          </Button>
                        </div>
                      )}
                      <McpConfigFields
                        disabled={activeBusy}
                        fields={detail.fields}
                        idPrefix="mcp-edit"
                        pluginId={detail.id}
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
            {detail && !detail.enabled && detail.testStatus === "healthy" && (
              <Button className="settings-action settings-action--quiet" disabled={activeBusy} onClick={() => onEnable(detail)}>
                启用服务
              </Button>
            )}
            {detail && activeTab === "configuration" && detail.fields.length > 0 && (
              <Button
                className="settings-action settings-action--primary"
                disabled={activeBusy}
                onClick={() => void submit()}
              >
                {submitting ? "保存中…" : "保存"}
              </Button>
            )}
          </div>
          <DialogCloseButton aria-label="关闭" className="mcp-plugin-editor__close" title="关闭" />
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
  const visible = useWorkspaceVisible();
  const marketQuery = useQuery({
    ...marketQueryOptions,
    enabled: visible,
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
