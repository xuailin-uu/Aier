import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Download,
  Eye,
  EyeOff,
  KeyRound,
  LoaderCircle,
  Pencil,
  Plus,
  Search,
  ServerCog,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { useNavigate } from "react-router-dom";

import {
  CopyButton,
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type AiApiFormat,
  type AiProvider,
  type AiModel,
  type AiIcon,
  type DeleteAiProviderPreview,
  type RemoteAiModel,
} from "../../lib/ipc/bindings";
import { AiIconField, AiIconName } from "./AiEntityIcon";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { pageItems } from "./ai-settings-pagination";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import { createRemoteModelRequest } from "./model-config";
import { formatProviderApiKeyPreview } from "./provider-api-key";
import {
  filterProviders,
  providerApiFormatLabel,
  providerApiFormatOptions,
  providerFormInitialValue,
  validateProviderForm,
  type ProviderApiFormatFilter,
  type ProviderFormErrors,
  type ProviderFormValue,
} from "./provider-form";
import { RemoteModelDialog } from "./RemoteModelDialog";
import {
  aiModelQueryKey,
  aiProviderQueryKey,
  invalidateAiModelsAndProviders,
  invalidateAiProviders,
} from "./queries";

export function AiProvidersPage() {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const providersQuery = useQuery({
    queryKey: aiProviderQueryKey,
    queryFn: () => commandData(commands.listAiProviders()),
  });
  const modelsQuery = useQuery({
    queryKey: aiModelQueryKey,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const [editingProvider, setEditingProvider] = useState<AiProvider | "new" | null>(null);
  const [busyProviderId, setBusyProviderId] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<{ provider: AiProvider; models: RemoteAiModel[]; truncated: boolean } | null>(null);
  const [catalogLoading, setCatalogLoading] = useState<AiProvider | null>(null);
  const [deletePreview, setDeletePreview] = useState<DeleteAiProviderPreview | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [apiFormatFilter, setApiFormatFilter] = useState<ProviderApiFormatFilter>("all");
  const [currentPage, setCurrentPage] = useState(1);

  const providers = providersQuery.data ?? [];
  const filteredProviders = useMemo(
    () => filterProviders(providers, search, apiFormatFilter),
    [apiFormatFilter, providers, search],
  );
  const providerPage = useMemo(
    () => pageItems(filteredProviders, currentPage),
    [currentPage, filteredProviders],
  );

  useEffect(() => {
    if (currentPage !== providerPage.currentPage) {
      setCurrentPage(providerPage.currentPage);
    }
  }, [currentPage, providerPage.currentPage]);

  const withProviderBusy = async (providerId: string, action: () => Promise<void>) => {
    if (busyProviderId === providerId) return;
    setBusyProviderId(providerId);
    setNotice(null);
    try {
      await action();
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyProviderId(null);
    }
  };

  const saveProvider = async (value: ProviderFormValue) => {
    if (editingProvider === null) return;
    const creating = editingProvider === "new";
    let created: AiProvider | null = null;
    if (creating) {
      created = await commandData(commands.createAiProvider(value));
    } else {
      await commandData(
        commands.updateAiProvider({
          id: editingProvider.id,
          name: value.name,
          icon: value.icon,
          baseUrl: value.baseUrl,
          apiFormat: value.apiFormat,
          apiKeyChange: value.apiKey
            ? { type: "replace", value: value.apiKey }
            : { type: "unchanged" },
        }),
      );
    }
    value.apiKey = "";
    setEditingProvider(null);
    await invalidateAiProviders(queryClient);
    showSaveSuccessToast(creating ? "模型供应商已创建。" : "模型供应商已保存。");
    if (created) await fetchModels(created);
  };

  const fetchModels = (provider: AiProvider) =>
    withProviderBusy(provider.id, async () => {
      setCatalogLoading(provider);
      try {
        const result = await commandData(
          commands.fetchAiProviderModels({ providerId: provider.id }),
        );
        setCatalog({ provider, models: result.models, truncated: result.truncated });
      } finally {
        setCatalogLoading(null);
      }
    });

  const previewDelete = (provider: AiProvider) =>
    withProviderBusy(provider.id, async () => {
      const preview = await commandData(
        commands.previewDeleteAiProvider({ providerId: provider.id }),
      );
      setDeletePreview(preview);
    });

  const confirmDelete = async () => {
    if (!deletePreview) return;
    try {
      await commandData(
        commands.deleteAiProvider({
          providerId: deletePreview.providerId,
          confirmationToken: deletePreview.confirmationToken,
        }),
      );
      setDeletePreview(null);
      await invalidateAiModelsAndProviders(queryClient);
    } catch (error) {
      setNotice(errorMessage(error));
    }
  };

  const addRemoteModel = async (providerId: string, modelId: string): Promise<AiModel> => {
    const created = await commandData(commands.createAiModel(createRemoteModelRequest(providerId, modelId)));
    await invalidateAiModelsAndProviders(queryClient);
    return created;
  };

  const removeRemoteModel = async (modelId: string) => {
    await commandData(commands.deleteAiModel({ modelId }));
    await invalidateAiModelsAndProviders(queryClient);
  };

  return (
    <section className="ai-settings" aria-labelledby="providers-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="providers-heading">模型供应商</h2>
          <p>管理 OpenAI 或 Anthropic 接口。API Key 使用当前 Windows 用户安全保护。</p>
        </div>
        <Button
          className="settings-action settings-action--primary"
          onClick={() => setEditingProvider("new")}
        >
          <Plus size={15} aria-hidden="true" />
          新增供应商
        </Button>
      </header>

      {notice && (
        <div className="settings-notice-row" role="alert">
          <p className="settings-notice settings-notice--error" key={notice}>{notice}</p>
          <Button
            className="settings-action settings-action--quiet"
            size="small"
            onClick={() => setNotice(null)}
          >
            关闭
          </Button>
        </div>
      )}

      {providersQuery.isLoading ? (
        <div className="settings-state"><LoaderCircle className="is-spinning" size={18} />正在读取供应商…</div>
      ) : providersQuery.isError ? (
        <div className="settings-state settings-state--error">{errorMessage(providersQuery.error)}</div>
      ) : providers.length === 0 ? (
        <div className="settings-empty">
          <ServerCog size={28} aria-hidden="true" />
          <h3>尚未配置模型供应商</h3>
          <p>先添加 API 根地址和密钥，再获取远端模型列表。</p>
          <Button
            className="settings-action settings-action--primary"
            onClick={() => setEditingProvider("new")}
          >
            <Plus size={15} />新增供应商
          </Button>
        </div>
      ) : (
        <>
          <div className="settings-filters settings-filters--providers">
            <label className="search-field">
              <Search size={15} aria-hidden="true" />
              <input
                aria-label="搜索模型供应商"
                placeholder="搜索供应商名称或 API 根地址"
                value={search}
                onChange={(event) => {
                  setSearch(event.target.value);
                  setCurrentPage(1);
                }}
              />
            </label>
            <Select
              value={apiFormatFilter}
              onValueChange={(value) => {
                setApiFormatFilter(value as ProviderApiFormatFilter);
                setCurrentPage(1);
              }}
            >
              <SelectTrigger aria-label="API 格式筛选"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="all">全部 API 格式</SelectItem>
                {providerApiFormatOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>{option.label}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {filteredProviders.length === 0 ? (
            <div className="settings-state">没有符合当前筛选条件的模型供应商。</div>
          ) : (
            <>
              <div className="settings-table-wrap">
                <table className="settings-table settings-table--providers">
            <thead>
              <tr>
                <th className="provider-name-column">供应商</th>
                <th>API 格式</th>
                <th>模型数</th>
                <th>密钥</th>
                <th><span className="sr-only">操作</span></th>
              </tr>
            </thead>
            <tbody>
              {providerPage.items.map((provider) => {
                const busy = busyProviderId === provider.id;
                return (
                  <tr key={provider.id}>
                    <td className="provider-name-column provider-name-cell">
                      <button className="settings-entity-link" type="button" title={provider.name} onClick={() => navigate(`/settings/ai/models?provider=${encodeURIComponent(provider.id)}`)}>
                        <AiIconName icon={provider.icon} kind="provider">{provider.name}</AiIconName>
                      </button>
                      <small title={provider.baseUrl}>{provider.baseUrl}</small>
                    </td>
                    <td>{providerApiFormatLabel(provider.apiFormat)}</td>
                    <td>{provider.modelCount}</td>
                    <td>
                      <ProviderApiKeyCell provider={provider} />
                    </td>
                    <td>
                      <div className="row-actions">
                        <Button
                          aria-label={busy && catalogLoading?.id === provider.id ? `正在获取 ${provider.name} 的模型` : `获取 ${provider.name} 的模型`}
                          className="settings-action settings-action--quiet settings-action--icon"
                          disabled={busy}
                          size="small"
                          title={busy && catalogLoading?.id === provider.id ? "获取中…" : "获取模型"}
                          onClick={() => void fetchModels(provider)}
                        >
                          {busy && catalogLoading?.id === provider.id ? <LoaderCircle className="is-spinning" size={14} /> : <Download size={14} />}
                        </Button>
                        <Button
                          aria-label={`编辑 ${provider.name}`}
                          className="settings-action settings-action--edit settings-action--icon"
                          disabled={busy}
                          size="small"
                          title="编辑"
                          onClick={() => setEditingProvider(provider)}
                        >
                          <Pencil size={14} />
                        </Button>
                        <Button
                          aria-label={`删除 ${provider.name}`}
                          className="settings-action settings-action--delete settings-action--icon"
                          disabled={busy}
                          size="small"
                          title="删除"
                          onClick={() => void previewDelete(provider)}
                        >
                          <Trash2 size={14} />
                        </Button>
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
                </table>
              </div>
              <AiSettingsPagination
                ariaLabel="模型供应商分页"
                currentPage={providerPage.currentPage}
                total={filteredProviders.length}
                onCurrentPageChange={setCurrentPage}
              />
            </>
          )}
        </>
      )}

      <ProviderDialog
        provider={editingProvider}
        onOpenChange={(open) => !open && setEditingProvider(null)}
        onSave={saveProvider}
      />
      {catalog && (
        <RemoteModelDialog
          catalog={catalog}
          configuredModels={modelsQuery.data ?? []}
          onOpenChange={(open) => !open && setCatalog(null)}
          onAdd={addRemoteModel}
          onRemove={removeRemoteModel}
          onGoToPool={() => {
            setCatalog(null);
            navigate("/settings/ai/models");
          }}
        />
      )}
      <AlertDialog.Root open={deletePreview !== null} onOpenChange={(open) => !open && setDeletePreview(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
            <AlertDialog.Content className="dialog-content dialog-content--small">
              <AlertDialog.Title>删除模型供应商</AlertDialog.Title>
              <AlertDialog.Description>
              将删除
              {deletePreview && (
                <AiIconName
                  icon={providers.find((provider) => provider.id === deletePreview.providerId)?.icon}
                  kind="provider"
                >
                  “{deletePreview.providerName}”
                </AiIconName>
              )}
              及其 {deletePreview?.modelCount ?? 0} 个模型配置。此操作无法撤销。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="el-button settings-action settings-action--quiet">
                取消
              </AlertDialog.Cancel>
              <AlertDialog.Action
                className="el-button settings-action settings-action--delete"
                onClick={() => void confirmDelete()}
              >
                确认删除
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </section>
  );
}

function ProviderApiKeyCell({ provider }: { provider: AiProvider }) {
  const [preview, setPreview] = useState<string | null>(null);
  const [previewFailed, setPreviewFailed] = useState(false);

  useEffect(() => {
    let active = true;
    setPreview(null);
    setPreviewFailed(false);
    if (!provider.hasApiKey) {
      return () => {
        active = false;
      };
    }

    void commandData(commands.revealAiProviderApiKey({ providerId: provider.id }))
      .then(({ apiKey }) => {
        if (active) setPreview(formatProviderApiKeyPreview(apiKey));
      })
      .catch(() => {
        if (active) setPreviewFailed(true);
      });

    return () => {
      active = false;
    };
  }, [provider.hasApiKey, provider.id]);

  if (!provider.hasApiKey) {
    return (
      <span className="settings-status">
        <KeyRound size={12} aria-hidden="true" />未保存
      </span>
    );
  }

  return (
    <div className="provider-api-key">
      <code
        className="provider-api-key__preview"
        title={previewFailed ? "API Key 预览读取失败" : "API Key 已隐藏中间字符"}
      >
        {previewFailed ? "读取失败" : preview ?? "读取中…"}
      </code>
      <CopyButton
        aria-label={`复制 ${provider.name} 的完整 API Key`}
        className="provider-api-key__copy"
        disabled={!preview && !previewFailed}
        idleLabel="复制"
        onCopySuccess={(apiKey) => {
          setPreview(formatProviderApiKeyPreview(apiKey));
          setPreviewFailed(false);
        }}
        text={async () => {
          const revealed = await commandData(
            commands.revealAiProviderApiKey({ providerId: provider.id }),
          );
          return revealed.apiKey;
        }}
        title="复制完整 API Key"
      />
    </div>
  );
}

function ProviderDialog({
  provider,
  onOpenChange,
  onSave,
}: {
  provider: AiProvider | "new" | null;
  onOpenChange: (open: boolean) => void;
  onSave: (value: ProviderFormValue) => Promise<void>;
}) {
  const existing = provider && provider !== "new" ? provider : null;
  const [name, setName] = useState("");
  const [icon, setIcon] = useState<AiIcon | null>(null);
  const [baseUrl, setBaseUrl] = useState("");
  const [apiFormat, setApiFormat] = useState<AiApiFormat>("chatCompletions");
  const [apiKey, setApiKey] = useState("");
  const [apiKeyDirty, setApiKeyDirty] = useState(false);
  const [apiKeyVisible, setApiKeyVisible] = useState(false);
  const [revealingApiKey, setRevealingApiKey] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [fieldErrors, setFieldErrors] = useState<ProviderFormErrors>({});
  const [error, setError] = useState<string | null>(null);
  const revealRequestId = useRef(0);

  useEffect(() => {
    revealRequestId.current += 1;
    const initialValue = providerFormInitialValue(provider);
    setName(initialValue.name);
    setIcon(initialValue.icon);
    setBaseUrl(initialValue.baseUrl);
    setApiFormat(initialValue.apiFormat);
    setApiKey(initialValue.apiKey);
    setApiKeyDirty(false);
    setApiKeyVisible(false);
    setRevealingApiKey(false);
    setFieldErrors({});
    setError(null);
  }, [provider]);

  const handleOpenChange = (open: boolean) => {
    if (!open) {
      revealRequestId.current += 1;
      setApiKey("");
      setApiKeyDirty(false);
      setApiKeyVisible(false);
    }
    onOpenChange(open);
  };

  const clearFieldError = (field: keyof ProviderFormErrors) => {
    setFieldErrors((current) => {
      if (!current[field]) return current;
      const next = { ...current };
      delete next[field];
      return next;
    });
  };

  const toggleApiKeyVisibility = async () => {
    if (apiKeyVisible) {
      setApiKeyVisible(false);
      if (existing && !apiKeyDirty) setApiKey("");
      return;
    }
    if (!existing || apiKeyDirty || apiKey) {
      setApiKeyVisible(true);
      return;
    }

    const requestId = revealRequestId.current + 1;
    revealRequestId.current = requestId;
    setRevealingApiKey(true);
    clearFieldError("apiKey");
    try {
      const revealed = await commandData(
        commands.revealAiProviderApiKey({ providerId: existing.id }),
      );
      if (revealRequestId.current !== requestId) return;
      setApiKey(revealed.apiKey);
      setApiKeyVisible(true);
    } catch (revealError) {
      if (revealRequestId.current !== requestId) return;
      setFieldErrors((current) => ({ ...current, apiKey: errorMessage(revealError) }));
    } finally {
      if (revealRequestId.current === requestId) setRevealingApiKey(false);
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const value: ProviderFormValue = {
      name: name.trim(),
      icon,
      baseUrl: baseUrl.trim(),
      apiFormat,
      apiKey: existing && !apiKeyDirty ? "" : apiKey,
    };
    const nextFieldErrors = validateProviderForm(value, !existing);
    if (Object.keys(nextFieldErrors).length > 0) {
      setFieldErrors(nextFieldErrors);
      setError(null);
      return;
    }
    setSubmitting(true);
    setFieldErrors({});
    setError(null);
    try {
      await onSave(value);
      setApiKey("");
    } catch (submitError) {
      const field = submitError instanceof AiCommandError ? submitError.detail.field : null;
      if (field === "name" || field === "baseUrl" || field === "apiKey") {
        setFieldErrors({ [field]: errorMessage(submitError) });
      } else {
        setError(errorMessage(submitError));
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog.Root open={provider !== null} onOpenChange={handleOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small provider-dialog">
          <form noValidate onSubmit={(event) => void submit(event)}>
            <div className="dialog-heading">
              <div>
                <Dialog.Title>{existing ? "编辑供应商" : "新增供应商"}</Dialog.Title>
                <Dialog.Description>系统按根地址和所选协议固定拼接模型列表与生成端点。</Dialog.Description>
              </div>
              <Dialog.Close
                aria-label="关闭"
                className="settings-dialog-close"
                title="关闭"
              >
                <X size={16} aria-hidden="true" />
              </Dialog.Close>
            </div>
            <div className="settings-form-grid">
              <div className="field-label settings-form-grid__wide">
                <label className="field-label__text" htmlFor="provider-name">
                  供应商名称<span className="field-required" aria-hidden="true">*</span>
                </label>
                <input
                  aria-describedby={fieldErrors.name ? "provider-name-error" : undefined}
                  aria-invalid={Boolean(fieldErrors.name)}
                  aria-required="true"
                  autoFocus
                  className="settings-field-control"
                  id="provider-name"
                  maxLength={80}
                  value={name}
                  onChange={(event) => {
                    setName(event.target.value);
                    clearFieldError("name");
                  }}
                />
                {fieldErrors.name && <small className="field-error" id="provider-name-error" role="alert">{fieldErrors.name}</small>}
              </div>
              <AiIconField label="供应商图标" value={icon} onChange={setIcon} />
              <div className="field-label settings-form-grid__wide">
                <label className="field-label__text" htmlFor="provider-base-url">
                  API 根地址<span className="field-required" aria-hidden="true">*</span>
                </label>
                <input
                  aria-describedby={fieldErrors.baseUrl ? "provider-base-url-hint provider-base-url-error" : "provider-base-url-hint"}
                  aria-invalid={Boolean(fieldErrors.baseUrl)}
                  aria-required="true"
                  className="settings-field-control"
                  id="provider-base-url"
                  maxLength={2048}
                  placeholder="https://api.example.com/v1"
                  type="url"
                  value={baseUrl}
                  onChange={(event) => {
                    setBaseUrl(event.target.value);
                    clearFieldError("baseUrl");
                  }}
                />
                <small id="provider-base-url-hint">{apiFormat === "anthropicMessages" ? "Anthropic 根地址须包含版本；DeepSeek 请填 https://api.deepseek.com/anthropic/v1。" : "仅允许 HTTPS；localhost/回环地址可使用 HTTP。"}</small>
                {fieldErrors.baseUrl && <small className="field-error" id="provider-base-url-error" role="alert">{fieldErrors.baseUrl}</small>}
              </div>
              <div className="field-label settings-form-grid__wide">
                <label className="field-label__text" htmlFor="provider-api-key">
                  API Key{!existing && <span className="field-required" aria-hidden="true">*</span>}
                </label>
                <div className="settings-password-field">
                  <input
                    aria-describedby={fieldErrors.apiKey ? "provider-api-key-hint provider-api-key-error" : "provider-api-key-hint"}
                    aria-invalid={Boolean(fieldErrors.apiKey)}
                    aria-required={!existing}
                    autoComplete="off"
                    className="settings-field-control"
                    id="provider-api-key"
                    maxLength={16384}
                    placeholder={existing && !apiKeyDirty ? "已保存，留空保持不变" : undefined}
                    type={apiKeyVisible ? "text" : "password"}
                    value={apiKey}
                    onChange={(event) => {
                      setApiKey(event.target.value);
                      setApiKeyDirty(true);
                      clearFieldError("apiKey");
                    }}
                  />
                  <button
                    aria-label={apiKeyVisible ? "隐藏 API Key" : "显示 API Key"}
                    className="settings-password-field__toggle"
                    disabled={submitting || revealingApiKey}
                    title={apiKeyVisible ? "隐藏 API Key" : "显示 API Key"}
                    type="button"
                    onClick={() => void toggleApiKeyVisibility()}
                  >
                    {revealingApiKey
                      ? <LoaderCircle className="is-spinning" size={16} aria-hidden="true" />
                      : apiKeyVisible
                        ? <EyeOff size={16} aria-hidden="true" />
                        : <Eye size={16} aria-hidden="true" />}
                  </button>
                </div>
                <small id="provider-api-key-hint">{existing ? "密钥按需读取；再次隐藏或关闭弹窗后会从表单清除。" : "密钥使用 Windows 当前用户安全保护。"}</small>
                {fieldErrors.apiKey && <small className="field-error" id="provider-api-key-error" role="alert">{fieldErrors.apiKey}</small>}
              </div>
              <div className="field-label settings-form-grid__wide">
                <span className="field-label__text">API 格式<span className="field-required" aria-hidden="true">*</span></span>
                <Select value={apiFormat} onValueChange={(value) => setApiFormat(value as AiApiFormat)}>
                  <SelectTrigger aria-label="API 格式" aria-required="true" className="w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    {providerApiFormatOptions.map((option) => (
                      <SelectItem key={option.value} value={option.value}>{option.label}</SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>
            {error && (
              <p className="form-error" key={error} role="alert">{error}</p>
            )}
            <div className="dialog-actions">
              <Dialog.Close
                className="el-button settings-action settings-action--quiet"
                disabled={submitting}
              >
                取消
              </Dialog.Close>
              <Button
                className="settings-action settings-action--primary"
                disabled={submitting}
                nativeType="submit"
              >
                {submitting && <LoaderCircle className="is-spinning" size={14} />}
                保存
              </Button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
