import { useEffect, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  CheckCircle2,
  Download,
  KeyRound,
  LoaderCircle,
  Pencil,
  Plus,
  Search,
  ServerCog,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { useNavigate } from "react-router-dom";

import {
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
  type AiProviderTestResult,
  type DeleteAiProviderPreview,
  type RemoteAiModel,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  configuredRemoteModelIds,
  createRemoteModelRequest,
} from "./model-config";
import { providerFormInitialValue, type ProviderFormValue } from "./provider-form";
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
  const [testResult, setTestResult] = useState<AiProviderTestResult | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const providers = providersQuery.data ?? [];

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
    if (editingProvider === "new") {
      await commandData(commands.createAiProvider(value));
    } else {
      await commandData(
        commands.updateAiProvider({
          id: editingProvider.id,
          name: value.name,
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

  const testProvider = (provider: AiProvider) =>
    withProviderBusy(provider.id, async () => {
      const result = await commandData(commands.testAiProvider({ providerId: provider.id }));
      setTestResult(result);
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

  const addRemoteModel = async (providerId: string, modelId: string) => {
    await commandData(commands.createAiModel(createRemoteModelRequest(providerId, modelId)));
    await invalidateAiModelsAndProviders(queryClient);
  };

  return (
    <section className="ai-settings" aria-labelledby="providers-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="providers-heading">模型供应商</h2>
          <p>管理 OpenAI 兼容接口。API Key 使用当前 Windows 用户安全保护。</p>
        </div>
        <button className="button button--primary" type="button" onClick={() => setEditingProvider("new")}>
          <Plus size={15} aria-hidden="true" />
          新增供应商
        </button>
      </header>

      {notice && (
        <div className="settings-notice settings-notice--error" role="alert">
          <span>{notice}</span>
          <button className="icon-button" type="button" aria-label="关闭提示" onClick={() => setNotice(null)}>
            <X size={14} />
          </button>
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
          <button className="button button--primary" type="button" onClick={() => setEditingProvider("new")}>
            <Plus size={15} />新增供应商
          </button>
        </div>
      ) : (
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
              {providers.map((provider) => {
                const busy = busyProviderId === provider.id;
                return (
                  <tr key={provider.id}>
                    <td>
                      <strong>{provider.name}</strong>
                      <small title={provider.baseUrl}>{provider.baseUrl}</small>
                    </td>
                    <td>{provider.apiFormat === "responses" ? "Responses" : "Chat Completions"}</td>
                    <td>{provider.modelCount}</td>
                    <td>
                      <span className="status-chip status-chip--success"><KeyRound size={12} />已保存</span>
                    </td>
                    <td>
                      <div className="row-actions">
                        <button className="button button--quiet" type="button" disabled={busy} onClick={() => void fetchModels(provider)}>
                          {busy && catalogLoading?.id === provider.id ? <LoaderCircle className="is-spinning" size={14} /> : <Download size={14} />}
                          获取模型
                        </button>
                        <button className="button button--quiet" type="button" disabled={busy || !provider.hasTestableModel} title={provider.hasTestableModel ? "发送简短测试请求" : "请先加入文本或多模态模型"} onClick={() => void testProvider(provider)}>
                          <Zap size={14} />测试
                        </button>
                        <button className="icon-button" type="button" aria-label={`编辑 ${provider.name}`} disabled={busy} onClick={() => setEditingProvider(provider)}>
                          <Pencil size={14} />
                        </button>
                        <button className="icon-button icon-button--destructive" type="button" aria-label={`删除 ${provider.name}`} disabled={busy} onClick={() => void previewDelete(provider)}>
                          <Trash2 size={14} />
                        </button>
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      <ProviderDialog
        provider={editingProvider}
        onOpenChange={(open) => !open && setEditingProvider(null)}
        onSave={saveProvider}
      />
      {catalog && (
        <RemoteModelDialog
          catalog={catalog}
          configuredModelIds={configuredRemoteModelIds(
            modelsQuery.data ?? [],
            catalog.provider.id,
          )}
          onOpenChange={(open) => !open && setCatalog(null)}
          onAdd={addRemoteModel}
          onGoToPool={() => {
            setCatalog(null);
            navigate("/settings/ai/models");
          }}
        />
      )}
      <TestResultDialog result={testResult} onOpenChange={(open) => !open && setTestResult(null)} />
      <AlertDialog.Root open={deletePreview !== null} onOpenChange={(open) => !open && setDeletePreview(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small">
            <AlertDialog.Title>删除模型供应商</AlertDialog.Title>
            <AlertDialog.Description>
              将删除“{deletePreview?.providerName}”及其 {deletePreview?.modelCount ?? 0} 个模型配置。此操作无法撤销。
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary">取消</AlertDialog.Cancel>
              <AlertDialog.Action className="button button--destructive" onClick={() => void confirmDelete()}>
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
  const [baseUrl, setBaseUrl] = useState("");
  const [apiFormat, setApiFormat] = useState<AiApiFormat>("chatCompletions");
  const [apiKey, setApiKey] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const initialValue = providerFormInitialValue(provider);
    setName(initialValue.name);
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
      await onSave({ name: name.trim(), baseUrl: baseUrl.trim(), apiFormat, apiKey });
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
                <Dialog.Description>系统按根地址固定拼接 OpenAI 兼容端点。</Dialog.Description>
              </div>
              <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
            </div>
            <div className="settings-form-grid">
              <label className="field-label">供应商名称<span className="field-required">必填</span>
                <input autoFocus maxLength={80} value={name} onChange={(event) => setName(event.target.value)} />
              </label>
              <label className="field-label settings-form-grid__wide">API 根地址<span className="field-required">必填</span>
                <input type="url" maxLength={2048} placeholder="https://api.example.com/v1" value={baseUrl} onChange={(event) => setBaseUrl(event.target.value)} />
                <small>仅允许 HTTPS；localhost/回环地址可使用 HTTP。</small>
              </label>
              <label className="field-label settings-form-grid__wide">API Key<span className="field-required">{existing ? "留空保持不变" : "必填"}</span>
                <input type="password" autoComplete="off" maxLength={16384} value={apiKey} onChange={(event) => setApiKey(event.target.value)} />
              </label>
              <div className="field-label settings-form-grid__wide"><span>API 格式</span>
                <Select value={apiFormat} onValueChange={(value) => setApiFormat(value as AiApiFormat)}>
                  <SelectTrigger className="w-full"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    <SelectItem value="chatCompletions">OpenAI Chat Completions</SelectItem>
                    <SelectItem value="responses">OpenAI Responses API</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>
            {error && <p className="form-error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary" disabled={submitting}>取消</Dialog.Close>
              <button className="button button--primary" type="submit" disabled={submitting}>
                {submitting && <LoaderCircle className="is-spinning" size={14} />}
                保存
              </button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function RemoteModelDialog({
  catalog,
  configuredModelIds,
  onOpenChange,
  onAdd,
  onGoToPool,
}: {
  catalog: { provider: AiProvider; models: RemoteAiModel[]; truncated: boolean };
  configuredModelIds: ReadonlySet<string>;
  onOpenChange: (open: boolean) => void;
  onAdd: (providerId: string, modelId: string) => Promise<void>;
  onGoToPool: () => void;
}) {
  const [search, setSearch] = useState("");
  const [scrollElement, setScrollElement] = useState<HTMLDivElement | null>(null);
  const [addingModelId, setAddingModelId] = useState<string | null>(null);
  const [addedModelIds, setAddedModelIds] = useState<Set<string>>(() => new Set());
  const [addError, setAddError] = useState<string | null>(null);
  const filtered = catalog.models.filter((model) =>
    model.id.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()),
  );
  const virtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => scrollElement,
    estimateSize: () => 42,
    overscan: 8,
  });

  const addModel = async (modelId: string) => {
    if (addingModelId || configuredModelIds.has(modelId) || addedModelIds.has(modelId)) return;
    setAddingModelId(modelId);
    setAddError(null);
    try {
      await onAdd(catalog.provider.id, modelId);
      setAddedModelIds((current) => new Set(current).add(modelId));
    } catch (error) {
      setAddError(errorMessage(error));
    } finally {
      setAddingModelId(null);
    }
  };

  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) setSearch("");
        onOpenChange(open);
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content remote-model-dialog">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>{catalog.provider.name} 的远端模型</Dialog.Title>
              <Dialog.Description>
                共 {catalog.models.length} 个模型，仅在本弹窗临时展示。
                {catalog.truncated ? " 结果已按上限截断。" : ""}
                添加时先按文本模型进入模型池，分类和参数可随后统一配置。
              </Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
          </div>
          <label className="search-field">
            <Search size={15} aria-hidden="true" />
            <input aria-label="搜索远端模型" placeholder="搜索模型 ID" value={search} onChange={(event) => setSearch(event.target.value)} />
          </label>
          {addError && (
            <div className="settings-notice settings-notice--error remote-model-dialog__notice" role="alert">
              <span>{addError}</span>
              <button className="icon-button" type="button" aria-label="关闭提示" onClick={() => setAddError(null)}><X size={14} /></button>
            </div>
          )}
          <div className="remote-model-list" ref={setScrollElement}>
            <div className="remote-model-list__canvas" style={{ height: virtualizer.getTotalSize() }}>
              {virtualizer.getVirtualItems().map((item) => {
                const model = filtered[item.index];
                if (!model) return null;
                const isAdded = configuredModelIds.has(model.id) || addedModelIds.has(model.id);
                const isAdding = addingModelId === model.id;
                return (
                  <div className="remote-model-row" key={model.id} style={{ transform: `translateY(${item.start}px)` }}>
                    <code title={model.id}>{model.id}</code>
                    <button
                      className="button button--quiet"
                      type="button"
                      disabled={addingModelId !== null || isAdded}
                      onClick={() => void addModel(model.id)}
                    >
                      {isAdding ? (
                        <LoaderCircle className="is-spinning" size={14} />
                      ) : isAdded ? (
                        <CheckCircle2 size={14} />
                      ) : (
                        <Plus size={14} />
                      )}
                      {isAdding ? "添加中" : isAdded ? "已添加" : "添加模型"}
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
          <div className="dialog-actions">
            <Dialog.Close className="button button--secondary">关闭</Dialog.Close>
            <button className="button button--primary" type="button" onClick={onGoToPool}>前往模型池</button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function TestResultDialog({ result, onOpenChange }: { result: AiProviderTestResult | null; onOpenChange: (open: boolean) => void }) {
  return (
    <Dialog.Root open={result !== null} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>模型测试成功</Dialog.Title>
              <Dialog.Description>HTTP 请求成功并返回了非空文本。</Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭"><X size={16} /></Dialog.Close>
          </div>
          <div className="test-result">
            <CheckCircle2 size={22} aria-hidden="true" />
            <dl>
              <div><dt>模型</dt><dd>{result?.modelId}</dd></div>
              <div><dt>耗时</dt><dd>{result?.latencyMs} ms</dd></div>
              <div><dt>响应</dt><dd>{result?.responseExcerpt}</dd></div>
            </dl>
          </div>
          <div className="dialog-actions"><Dialog.Close className="button button--primary">完成</Dialog.Close></div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
