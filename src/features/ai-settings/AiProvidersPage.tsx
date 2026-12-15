import { toast } from "sonner";
import { SecretField, SettingsEntry } from "../../components/ui";
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Download,
  Copy,
  LoaderCircle,
  Cpu,
  Plus,
  Search,
  ServerCog,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { useNavigate } from "react-router-dom";

import {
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
import { AiEntityIcon, AiIconField, AiIconName, serviceBrand } from "./AiEntityIcon";
import { AiSettingsPagination } from "./AiSettingsPagination";
import { pageItems } from "./ai-settings-pagination";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import { createRemoteModelRequest } from "./model-config";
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
  const [catalog, setCatalog] = useState<{
    provider: AiProvider;
    models: RemoteAiModel[];
    truncated: boolean;
  } | null>(null);
  const [catalogLoading, setCatalogLoading] = useState<AiProvider | null>(null);
  const [deletePreview, setDeletePreview] = useState<DeleteAiProviderPreview | null>(null);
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
    try {
      await action();
    } catch (error) {
      toast.error(errorMessage(error));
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
          apiKeyChange: value.apiKey ? { type: "replace", value: value.apiKey } : { type: "unchanged" },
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
        const result = await commandData(commands.fetchAiProviderModels({ providerId: provider.id }));
        setCatalog({ provider, models: result.models, truncated: result.truncated });
      } finally {
        setCatalogLoading(null);
      }
    });

  const previewDelete = (provider: AiProvider) =>
    withProviderBusy(provider.id, async () => {
      const preview = await commandData(commands.previewDeleteAiProvider({ providerId: provider.id }));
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
      toast.error(errorMessage(error));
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
        <Button className="settings-action settings-action--primary" onClick={() => setEditingProvider("new")}>
          <Plus size={15} aria-hidden="true" />
          新增供应商
        </Button>
      </header>

      {providersQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取供应商…
        </div>
      ) : providersQuery.isError ? (
        <div className="settings-state settings-state--error">{errorMessage(providersQuery.error)}</div>
      ) : providers.length === 0 ? (
        <div className="settings-empty">
          <ServerCog size={28} aria-hidden="true" />
          <h3>尚未配置模型供应商</h3>
          <p>先添加 API 根地址和密钥，再获取远端模型列表。</p>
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
              <SelectTrigger aria-label="API 格式筛选">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">全部 API 格式</SelectItem>
                {providerApiFormatOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {filteredProviders.length === 0 ? (
            <div className="settings-state">没有符合当前筛选条件的模型供应商。</div>
          ) : (
            <>
              {providerPage.items.map((provider) => (
                <SettingsEntry
                  key={provider.id}
                  name={provider.name}
                  icon={<AiEntityIcon icon={provider.icon} fallbackBrand={serviceBrand(provider.name)} kind="provider" size={24} />}
                  detail={
                    <span title={provider.baseUrl}>
                      {providerApiFormatLabel(provider.apiFormat)} · {provider.modelCount} 个模型 ·{" "}
                      {provider.baseUrl}
                    </span>
                  }
                  disabled={busyProviderId === provider.id}
                  onEdit={() => setEditingProvider(provider)}
                  actions={[
                    { label: "获取模型", icon: Download, run: () => void fetchModels(provider) },
                    {
                      label: "查看模型",
                      icon: Cpu,
                      run: () => navigate("/settings/ai/models?provider=" + encodeURIComponent(provider.id)),
                    },
                    {
                      label: "复制 API Key",
                      icon: Copy,
                      disabled: !provider.hasApiKey,
                      run: () => void copyProviderKey(provider.id),
                    },
                    { label: "删除", icon: Trash2, destructive: true, run: () => void previewDelete(provider) },
                  ]}
                >
                  {catalogLoading?.id === provider.id && (
                    <LoaderCircle className="is-spinning" size={15} aria-label="正在获取模型" />
                  )}
                  {!provider.hasApiKey && <span className="settings-entry__status">缺少密钥</span>}
                </SettingsEntry>
              ))}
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

async function copyProviderKey(providerId: string) {
  try {
    const { apiKey } = await commandData(commands.revealAiProviderApiKey({ providerId }));
    await navigator.clipboard.writeText(apiKey);
    toast.success("API Key 已复制");
  } catch {
    toast.error("无法复制 API Key");
  }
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
  const [submitting, setSubmitting] = useState(false);
  const [fieldErrors, setFieldErrors] = useState<ProviderFormErrors>({});

  useEffect(() => {
    const initialValue = providerFormInitialValue(provider);
    setName(initialValue.name);
    setIcon(initialValue.icon);
    setBaseUrl(initialValue.baseUrl);
    setApiFormat(initialValue.apiFormat);
    setApiKey(initialValue.apiKey);
    setFieldErrors({});
  }, [provider]);

  const handleOpenChange = (open: boolean) => {
    if (!open) setApiKey("");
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

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const value: ProviderFormValue = {
      name: name.trim(),
      icon,
      baseUrl: baseUrl.trim(),
      apiFormat,
      apiKey,
    };
    const nextFieldErrors = validateProviderForm(value, !existing);
    if (Object.keys(nextFieldErrors).length > 0) {
      setFieldErrors(nextFieldErrors);
      toast.error("请检查供应商的必填项和格式");
      return;
    }
    setSubmitting(true);
    setFieldErrors({});
    try {
      await onSave(value);
      setApiKey("");
    } catch (submitError) {
      const field = submitError instanceof AiCommandError ? submitError.detail.field : null;
      if (field === "name" || field === "baseUrl" || field === "apiKey") {
        setFieldErrors({ [field]: errorMessage(submitError) });
      } else {
        toast.error(errorMessage(submitError));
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
                <SecretField
                  key={existing?.id ?? "new"}
                  label="API Key"
                  saved={existing?.hasApiKey ? { type: "provider", providerId: existing.id } : undefined}
                  aria-describedby={fieldErrors.apiKey ? "provider-api-key-hint provider-api-key-error" : "provider-api-key-hint"}
                  aria-invalid={Boolean(fieldErrors.apiKey)}
                  aria-required={!existing}
                  id="provider-api-key"
                  maxLength={16384}
                  disabled={submitting}
                  value={apiKey}
                  onChange={(event) => {
                    setApiKey(event.target.value);
                    clearFieldError("apiKey");
                  }}
                />
                <small id="provider-api-key-hint">{existing ? "留空保留当前密钥，输入新值可替换。" : "密钥使用 Windows 当前用户安全保护。"}</small>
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
