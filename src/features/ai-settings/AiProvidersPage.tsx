import { useEffect, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Download,
  KeyRound,
  LoaderCircle,
  Pencil,
  Plus,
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
import { commandData, errorMessage } from "./ipc";
import { createRemoteModelRequest } from "./model-config";
import { providerFormInitialValue, type ProviderFormValue } from "./provider-form";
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
  const [currentPage, setCurrentPage] = useState(1);

  const providers = providersQuery.data ?? [];
  const providerPage = pageItems(providers, currentPage);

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
    let created: AiProvider | null = null;
    if (editingProvider === "new") {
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
          <div className="settings-table-wrap">
            <table className="settings-table">
            <thead>
              <tr>
                <th>供应商</th>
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
                    <td>
                      <button className="settings-entity-link" type="button" onClick={() => navigate(`/settings/ai/models?provider=${encodeURIComponent(provider.id)}`)}>
                        <AiIconName icon={provider.icon} kind="provider">{provider.name}</AiIconName>
                      </button>
                      <small title={provider.baseUrl}>{provider.baseUrl}</small>
                    </td>
                    <td>{provider.apiFormat === "responses" ? "Responses" : provider.apiFormat === "anthropicMessages" ? "Anthropic Messages" : "Chat Completions"}</td>
                    <td>{provider.modelCount}</td>
                    <td>
                      <span className="settings-status">
                        <KeyRound size={12} />已保存
                      </span>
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
            total={providers.length}
            onCurrentPageChange={setCurrentPage}
          />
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
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const initialValue = providerFormInitialValue(provider);
    setName(initialValue.name);
    setIcon(initialValue.icon);
    setBaseUrl(initialValue.baseUrl);
    setApiFormat(initialValue.apiFormat);
    setApiKey(initialValue.apiKey);
    setError(null);
  }, [provider]);

  const handleOpenChange = (open: boolean) => {
    if (!open) setApiKey("");
    onOpenChange(open);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim() || !baseUrl.trim() || (!existing && !apiKey.trim())) {
      setError("请填写全部必填字段");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await onSave({ name: name.trim(), icon, baseUrl: baseUrl.trim(), apiFormat, apiKey });
      setApiKey("");
    } catch (submitError) {
      setApiKey("");
      setError(errorMessage(submitError));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog.Root open={provider !== null} onOpenChange={handleOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small">
          <form onSubmit={(event) => void submit(event)}>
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
              <label className="field-label">供应商名称<span className="field-required">必填</span>
                <input
                  autoFocus
                  className="settings-field-control"
                  maxLength={80}
                  value={name}
                  onChange={(event) => setName(event.target.value)}
                />
              </label>
              <AiIconField label="供应商图标" value={icon} onChange={setIcon} />
              <label className="field-label settings-form-grid__wide">API 根地址<span className="field-required">必填</span>
                <input
                  className="settings-field-control"
                  type="url"
                  maxLength={2048}
                  placeholder="https://api.example.com/v1"
                  value={baseUrl}
                  onChange={(event) => setBaseUrl(event.target.value)}
                />
                <small>{apiFormat === "anthropicMessages" ? "Anthropic 根地址须包含版本；DeepSeek 请填 https://api.deepseek.com/anthropic/v1。" : "仅允许 HTTPS；localhost/回环地址可使用 HTTP。"}</small>
              </label>
              <label className="field-label settings-form-grid__wide">API Key<span className="field-required">{existing ? "留空保持不变" : "必填"}</span>
                <input
                  className="settings-field-control"
                  type="password"
                  autoComplete="off"
                  maxLength={16384}
                  value={apiKey}
                  onChange={(event) => setApiKey(event.target.value)}
                />
              </label>
              <div className="field-label settings-form-grid__wide"><span>API 格式</span>
                <Select value={apiFormat} onValueChange={(value) => setApiFormat(value as AiApiFormat)}>
                  <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value="chatCompletions">OpenAI Chat Completions</SelectItem>
                    <SelectItem value="responses">OpenAI Responses API</SelectItem>
                    <SelectItem value="anthropicMessages">Anthropic Messages API</SelectItem>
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
