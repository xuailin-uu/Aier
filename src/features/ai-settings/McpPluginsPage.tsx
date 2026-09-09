import { useEffect, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Boxes,
  Cloud,
  Eye,
  KeyRound,
  LoaderCircle,
  Pencil,
  Search,
  Store,
  TestTube2,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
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
  type McpPluginListFilter,
  type McpPluginSummary,
  type McpPluginTestStatus,
  type McpTransportKind,
} from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { AI_SETTINGS_PAGE_SIZE } from "./ai-settings-pagination";
import { commandData, errorMessage } from "./ipc";
import { McpConfigFields } from "./McpConfigFields";
import "./mcp-plugins.css";

const pluginQueryPrefix = ["mcp-plugins"] as const;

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
  const [notice, setNotice] = useState<string | null>(null);
  const [detailId, setDetailId] = useState<string | null>(searchParams.get("plugin"));
  const [editing, setEditing] = useState<McpPluginDetail | null>(null);
  const [uninstall, setUninstall] = useState<{
    pluginId: string;
    name: string;
    removesLocalArtifact: boolean;
    confirmationToken: string;
  } | null>(null);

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
  useEffect(() => {
    const requested = searchParams.get("plugin");
    if (requested) setDetailId(requested);
  }, [searchParams]);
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
    if (busyPluginId) return;
    setBusyPluginId(pluginId);
    setNotice(null);
    try {
      await action();
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyPluginId(null);
    }
  };

  const testPlugin = (plugin: McpPluginSummary | McpPluginDetail) =>
    withBusy(plugin.id, async () => {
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

  const openDetail = (pluginId: string) => {
    setDetailId(pluginId);
    setSearchParams({ plugin: pluginId }, { replace: true });
  };

  const closeDetail = () => {
    if (busyPluginId !== null) {
      void commands.cancelMcpPluginOperation(ownerId);
    }
    setDetailId(null);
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
    if (!uninstall) return;
    const preview = uninstall;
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
        <Button
          className="settings-action settings-action--primary"
          onClick={() => navigate("/settings/ai/mcp-market")}
        >
          <Store size={15} aria-hidden="true" />
          浏览 MCP 市场
        </Button>
      </header>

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
          <p>{data.totalCount === 0 && !query && filter === "all" ? "前往 MCP 市场选择服务，安装后会在这里统一管理。" : "请调整搜索词或筛选条件。"}</p>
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
                  <th>启用</th>
                  <th><span className="sr-only">操作</span></th>
                </tr>
              </thead>
              <tbody>
                {data.items.map((plugin) => {
                  const busy = busyPluginId === plugin.id;
                  return (
                    <tr key={plugin.id}>
                      <td className="mcp-plugins__name-cell">
                        <button className="settings-entity-link" type="button" onClick={() => openDetail(plugin.id)}>
                          <AiEntityIcon
                            icon={plugin.icon ? { source: "url", value: plugin.icon } : null}
                            kind="provider"
                            size={28}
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
                      <td>
                        <Switch
                          aria-label={`${plugin.enabled ? "停用" : "启用"} ${plugin.name}`}
                          checked={plugin.enabled}
                          disabled={busyPluginId !== null}
                          onCheckedChange={(checked) => void setEnabled(plugin, checked)}
                        />
                      </td>
                      <td>
                        <div className="row-actions">
                          <Button
                            aria-label={`查看 ${plugin.name}`}
                            className="settings-action settings-action--quiet settings-action--icon"
                            disabled={busy}
                            size="small"
                            title="查看详情"
                            onClick={() => openDetail(plugin.id)}
                          ><Eye size={14} /></Button>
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
                            onClick={() => {
                              setDetailId(plugin.id);
                              void commandData(commands.getMcpPlugin({ pluginId: plugin.id }))
                                .then(setEditing)
                                .catch((error) => setNotice(errorMessage(error)));
                            }}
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

      <PluginDetailDialog
        busy={busyPluginId === detailId}
        detail={detailQuery.data ?? null}
        error={detailQuery.error ? errorMessage(detailQuery.error) : null}
        loading={detailQuery.isLoading}
        open={detailId !== null && editing === null}
        onAuthorize={(plugin) => void withBusy(plugin.id, async () => {
          const authorized = await commandData(commands.authorizeMcpPlugin({ ownerId, pluginId: plugin.id }));
          await refresh(plugin.id);
          if (authorized.testStatus === "healthy") toast.success("授权完成，连接正常");
        })}
        onClose={closeDetail}
        onEdit={setEditing}
        onRetry={() => void detailQuery.refetch()}
        onTest={(plugin) => void testPlugin(plugin)}
        onUninstall={(plugin) => void previewUninstall(plugin)}
      />
      <PluginEditDialog
        plugin={editing}
        ownerId={ownerId}
        onOpenChange={(open) => !open && setEditing(null)}
        onSaved={async (plugin) => {
          setEditing(null);
          await refresh(plugin.id);
          showSaveSuccessToast(`${plugin.name} 配置已保存。`);
        }}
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

function PluginDetailDialog({
  busy,
  detail,
  error,
  loading,
  open,
  onAuthorize,
  onClose,
  onEdit,
  onRetry,
  onTest,
  onUninstall,
}: {
  busy: boolean;
  detail: McpPluginDetail | null;
  error: string | null;
  loading: boolean;
  open: boolean;
  onAuthorize: (plugin: McpPluginDetail) => void;
  onClose: () => void;
  onEdit: (plugin: McpPluginDetail) => void;
  onRetry: () => void;
  onTest: (plugin: McpPluginDetail) => void;
  onUninstall: (plugin: McpPluginDetail) => void;
}) {
  return (
    <Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content mcp-plugin-detail">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>{detail?.name ?? "插件详情"}</Dialog.Title>
              <Dialog.Description>{detail?.canonicalName ?? "已安装 MCP 服务信息"}</Dialog.Description>
            </div>
            <Dialog.Close aria-label="关闭" className="settings-dialog-close" title="关闭">
              <X size={16} />
            </Dialog.Close>
          </div>
          {loading && <div className="settings-state"><LoaderCircle className="is-spinning" size={18} />正在读取详情…</div>}
          {error && (
            <div className="settings-state" role="alert">
              <p>{error}</p>
              <Button className="settings-action settings-action--quiet" onClick={onRetry}>重试</Button>
            </div>
          )}
          {detail && (
            <div className="mcp-plugin-detail__body">
              <dl className="mcp-plugin-detail__facts">
                <div><dt>来源</dt><dd>{detail.source === "officialRegistry" ? "Official Registry" : detail.source === "curated" ? "应用兼容清单" : "LobeHub 受限清单"}</dd></div>
                <div><dt>版本</dt><dd>{detail.version}</dd></div>
                <div><dt>安装方式</dt><dd>{detail.installKind.toUpperCase()}</dd></div>
                <div><dt>传输协议</dt><dd>{transportLabels[detail.transport]}</dd></div>
                <div><dt>服务器</dt><dd>{detail.serverName ?? "—"}{detail.serverVersion ? ` ${detail.serverVersion}` : ""}</dd></div>
                <div><dt>协议版本</dt><dd>{detail.protocolVersion ?? "—"}</dd></div>
                <div><dt>安装时间</dt><dd>{new Date(detail.installedAt).toLocaleString()}</dd></div>
                <div><dt>本地文件</dt><dd>{detail.artifactInstalled ? "已安装" : "不适用"}</dd></div>
              </dl>
              <section>
                <h3>最近测试</h3>
                <PluginStatus plugin={detail} />
                {detail.lastErrorMessage && <p className="mcp-plugin-detail__error">{detail.lastErrorMessage}</p>}
              </section>
              {(detail.oauthSupported || detail.fields.some((field) => field.secret)) && (
                <section>
                  <h3>凭据</h3>
                  <ul className="mcp-plugin-detail__credentials">
                    {detail.oauthSupported && <li><KeyRound size={14} />OAuth：{detail.oauthConfigured ? "已配置" : "未配置"}</li>}
                    {detail.fields.filter((field) => field.secret).map((field) => (
                      <li key={field.id}><KeyRound size={14} />{field.label}：{detail.secretConfigured[field.id] ? "已配置" : "未配置"}</li>
                    ))}
                  </ul>
                </section>
              )}
              <CapabilitySection title="工具" items={detail.capabilities.tools ?? []} />
              <CapabilitySection title="Prompt" items={detail.capabilities.prompts ?? []} />
              <CapabilitySection title="资源" items={detail.capabilities.resources ?? []} />
            </div>
          )}
          <div className="dialog-actions mcp-plugin-detail__actions">
            {detail && detail.oauthSupported && (
              <Button className="settings-action settings-action--quiet" disabled={busy} onClick={() => onAuthorize(detail)}>
                <KeyRound size={14} />{detail.oauthConfigured ? "重新授权" : "登录并授权"}
              </Button>
            )}
            {detail && (
              <Button className="settings-action settings-action--quiet" disabled={busy} onClick={() => onTest(detail)}>
                {busy ? <LoaderCircle className="is-spinning" size={14} /> : <TestTube2 size={14} />}测试连接
              </Button>
            )}
            {detail && (
              <Button className="settings-action settings-action--edit" disabled={busy} onClick={() => onEdit(detail)}>
                <Pencil size={14} />编辑
              </Button>
            )}
            {detail && (
              <Button className="settings-action settings-action--delete" disabled={busy} onClick={() => onUninstall(detail)}>
                <Trash2 size={14} />卸载
              </Button>
            )}
            <Dialog.Close className="el-button settings-action settings-action--quiet">关闭</Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function CapabilitySection({
  title,
  items,
}: {
  title: string;
  items: Array<{ name: string; description: string | null; uri: string | null }>;
}) {
  if (items.length === 0) return null;
  return (
    <section>
      <h3>{title}<span>{items.length}</span></h3>
      <ul className="mcp-plugin-detail__capabilities">
        {items.map((item) => (
          <li key={`${item.name}-${item.uri ?? ""}`}>
            <strong>{item.name}</strong>
            {item.description && <span>{item.description}</span>}
            {item.uri && <code>{item.uri}</code>}
          </li>
        ))}
      </ul>
    </section>
  );
}

function PluginEditDialog({
  plugin,
  ownerId,
  onOpenChange,
  onSaved,
}: {
  plugin: McpPluginDetail | null;
  ownerId: string;
  onOpenChange: (open: boolean) => void;
  onSaved: (plugin: McpPluginDetail) => Promise<void>;
}) {
  const [values, setValues] = useState<Record<string, string>>({});
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setValues(plugin?.values ?? {});
    setError(null);
  }, [plugin]);

  const close = (open: boolean) => {
    if (!open && submitting) {
      void commands.cancelMcpPluginOperation(ownerId);
    }
    onOpenChange(open);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!plugin) return;
    setSubmitting(true);
    setError(null);
    try {
      const updated = await commandData(commands.updateMcpPlugin({
        ownerId,
        pluginId: plugin.id,
        values,
      }));
      await onSaved(updated);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog.Root open={plugin !== null} onOpenChange={close}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small mcp-plugin-edit">
          <form noValidate onSubmit={(event) => void submit(event)}>
            <div className="dialog-heading">
              <div>
                <Dialog.Title>编辑插件配置</Dialog.Title>
                <Dialog.Description>保存前会测试候选配置；失败时原配置保持不变。</Dialog.Description>
              </div>
              <Dialog.Close aria-label="关闭" className="settings-dialog-close" title="关闭"><X size={16} /></Dialog.Close>
            </div>
            {plugin && (
              <div className="settings-form-grid">
                <McpConfigFields
                  disabled={submitting}
                  fields={plugin.fields}
                  idPrefix="mcp-edit"
                  ownerId={ownerId}
                  secretConfigured={plugin.secretConfigured}
                  values={values}
                  onChange={(id, value) => setValues((current) => ({ ...current, [id]: value }))}
                />
              </div>
            )}
            {error && <p className="form-error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="el-button settings-action settings-action--quiet">取消</Dialog.Close>
              <Button className="settings-action settings-action--primary" disabled={submitting} nativeType="submit">
                {submitting && <LoaderCircle className="is-spinning" size={14} />}保存并测试
              </Button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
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
