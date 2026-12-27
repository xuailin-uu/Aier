import {
  runWorkspaceOperation, usePageValue, useSettingsResidency, useWorkspaceLease, useWorkspaceVisible,
} from "../../lib/workspace-resources";
import { SearchField } from "../../components/ui/SearchField";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import { useSettingsOperation } from "../../lib/settings-operation";
import { toast } from "sonner";
import { SecretField, SettingsEntry } from "../../components/ui";
import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  ChevronDown,
  KeyRound,
  Plug,
  RotateCcw,
  ShieldCheck,
  Download,
  Copy,
  LoaderCircle,
  Cpu,
  Plus,
  ServerCog,
  Trash2,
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
  type OAuthService,
  type AiProvider,
  type AiProviderApiKey,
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
  providerAuthFilterOptions,
  providerFormInitialValue,
  validateProviderForm,
  type ProviderApiFormatFilter,
  type ProviderAuthFilter,
  type ProviderFormErrors,
  type ProviderFormValue,
} from "./provider-form";
import { ProviderCatalog, ProviderPlatforms, useProviderProbe } from "./ProviderCatalog";
import { isCustomProviderBaseUrl, providerPresets, type ProviderPreset } from "./provider-presets";
import "./provider-dialog.css";
import { RemoteModelDialog } from "./RemoteModelDialog";
import {
  aiModelQueryKey,
  aiProviderQueryKey,
  invalidateAiModelsAndProviders,
} from "./queries";

const path = "/settings/ai/providers";

export function AiProvidersPage() {
  const visible = useWorkspaceVisible();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const providersQuery = useQuery({
    enabled: visible,
    queryKey: aiProviderQueryKey,
    queryFn: () => commandData(commands.listAiProviders()),
  });
  const modelsQuery = useQuery({
    enabled: visible,
    queryKey: aiModelQueryKey,
    queryFn: () => commandData(commands.listAiModels()),
  });
  const [editingProvider, setEditingProvider] = useState<AiProvider | "new" | null>(null);
  const [renewing, setRenewing] = useState(false);
  const [busyProviderId, setBusyProviderId] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<{
    provider: AiProvider;
    apiKeyId?: string | null;
    apiKeyLabel?: string | null;
    models: RemoteAiModel[];
    truncated: boolean;
  } | null>(null);
  const [catalogLoading, setCatalogLoading] = useState<AiProvider | null>(null);
  const [deletePreview, setDeletePreview] = useState<DeleteAiProviderPreview | null>(null);
  const [search, setSearch] = useState("");
  const [apiFormatFilter, setApiFormatFilter] = usePageValue<ProviderApiFormatFilter>(path, "apiFormat", "all");
  const [authFilter, setAuthFilter] = usePageValue<ProviderAuthFilter>(path, "auth", "all");
  const [currentPage, setCurrentPage] = usePageValue(path, "page", 1);
  useSettingsResidency(path, busyProviderId || catalogLoading ? "pending" :
    deletePreview || catalog ? "dirty" : "clean");
  useWorkspaceLease(path, search !== "", "dirty");

  const authorizedHere = useRef(false);
  const login = useSettingsOperation(path, ["providerLogin"], ({ status, result, error }, owner) => {
    const attached = authorizedHere.current && editingProvider &&
      (editingProvider === "new" ? owner.subject === null : owner.subject === editingProvider.id);
    authorizedHere.current = false;
    if (status === "cancelled") return;
    if (error) { toast.error(error.message); return; }
    if (result?.kind !== "providerLogin") return;
    void runWorkspaceOperation(path, async () => {
      // Only continue the original interactive save flow while the same
      // dialog is attached. A resumed window must never fetch models again.
      if (attached) {
        const saved = (await commandData(commands.listAiProviders())).find(item => item.id === result.value);
        if (saved) { await finishSave(saved, owner.subject === null); return; }
      }
      await invalidateAiModelsAndProviders(queryClient);
      showSaveSuccessToast("供应商授权已保存");
    }).catch(reason => toast.error(errorMessage(reason)));
  });
  const providers = providersQuery.data ?? [];
  const filteredProviders = useMemo(
    () => filterProviders(providers, search, apiFormatFilter, authFilter),
    [apiFormatFilter, authFilter, providers, search],
  );
  const providerPage = useMemo(
    () => pageItems(filteredProviders, currentPage),
    [currentPage, filteredProviders],
  );

  useEffect(() => {
    if (providersQuery.data && currentPage !== providerPage.currentPage) {
      setCurrentPage(providerPage.currentPage);
    }
  }, [currentPage, providerPage.currentPage, providersQuery.data]);

  const withProviderBusy = async (providerId: string, action: () => Promise<void>) => {
    if (busyProviderId === providerId) return;
    setBusyProviderId(providerId);
    try {
      await runWorkspaceOperation(path, action);
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyProviderId(null);
    }
  };

  const saveProvider = async (
    value: ProviderFormValue,
    modelIds: string[],
    primaryApiKeyLabel: string,
    extraApiKeys: { label: string; apiKey: string }[],
  ) => {
    if (editingProvider === null) return;
    const creating = editingProvider === "new";
    if (creating) {
      await commandData(
        commands.createAiProvider({
          ...value,
          modelIds,
          primaryApiKeyLabel: primaryApiKeyLabel.trim() || null,
          extraApiKeys,
        }),
      );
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
    await runWorkspaceOperation(path, () => finishSave(null, creating, modelIds.length));
  };

  const finishSave = async (created: AiProvider | null, creating: boolean, imported = 0) => {
    setEditingProvider(null);
    setRenewing(false);
    await invalidateAiModelsAndProviders(queryClient);
    const message = creating ? "模型供应商已创建。" : "模型供应商已保存。";
    showSaveSuccessToast(imported ? `已创建供应商并添加 ${imported} 个模型` : message);
    if (created) await fetchModels(created);
  };

  const fetchModels = (provider: AiProvider, apiKeyId?: string | null) =>
    withProviderBusy(provider.id, async () => {
      setCatalogLoading(provider);
      try {
        const result = await commandData(
          commands.fetchAiProviderModels({ providerId: provider.id, apiKeyId: apiKeyId ?? null }),
        );
        const selectedKey = apiKeyId ? (provider.apiKeys ?? []).find((entry) => entry.id === apiKeyId) : undefined;
        setCatalog({
          provider,
          apiKeyId: apiKeyId ?? null,
          apiKeyLabel: selectedKey?.label ?? null,
          models: result.models,
          truncated: result.truncated,
        });
      } catch (error) {
        toast.error("获取模型失败", { description: errorMessage(error) + "。可在供应商菜单重新获取模型。" });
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
    await withProviderBusy(deletePreview.providerId, async () => {
      await commandData(
        commands.deleteAiProvider({
          providerId: deletePreview.providerId,
          confirmationToken: deletePreview.confirmationToken,
        }),
      );
      setDeletePreview(null);
      await invalidateAiModelsAndProviders(queryClient);
    });
  };

  const addRemoteModel = async (providerId: string, modelId: string, apiKeyId?: string | null): Promise<AiModel> =>
    runWorkspaceOperation(path, async () => {
      const created = await commandData(
        commands.createAiModel(createRemoteModelRequest(providerId, modelId, catalog?.provider.modelPrefix, apiKeyId)),
      );
      await invalidateAiModelsAndProviders(queryClient);
      return created;
    });

  const removeRemoteModel = async (modelId: string) =>
    runWorkspaceOperation(path, async () => {
      await commandData(commands.deleteAiModel({ modelId }));
      await invalidateAiModelsAndProviders(queryClient);
    });

  return (
    <section className="ai-settings" aria-labelledby="providers-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="providers-heading">模型供应商</h2>
          <p>使用 API Key 或 OAuth 连接模型服务。本机凭据由当前 Windows 用户保护。</p>
        </div>
        <Button className="settings-action settings-action--primary" onClick={() => setEditingProvider("new")}>
          <Plus size={15} aria-hidden="true" />
          新增供应商
        </Button>
      </header>

      {!editingProvider && login.pending && (
        <div className="settings-state" role="status">
          {login.value?.progress?.kind === "deviceCode" ? "请核对设备码 " + login.value.progress.value : "正在等待供应商授权"}
          <Button className="settings-action settings-action--quiet" disabled={login.cancelling} onClick={() => void login.cancel()}>
            取消授权
          </Button>
        </div>
      )}
      {providersQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取供应商…
        </div>
      ) : providersQuery.isError ? (
        <div className="settings-state settings-state--error">{errorMessage(providersQuery.error)}</div>
      ) : providers.length === 0 ? (
        <div className="empty-panel settings-empty">
          <ServerCog size={28} aria-hidden="true" />
          <h3>尚未配置模型供应商</h3>
          <p>添加供应商并完成授权后，即可获取远端模型。</p>
        </div>
      ) : (
        <>
          <div className="settings-filters settings-filters--providers">
            <SearchField
              aria-label="搜索模型供应商"
              placeholder="搜索供应商名称或 API 根地址"
              value={search}
              onValueChange={value => {
                setSearch(value);
                setCurrentPage(1);
              }}
            />
            <Select
              value={authFilter}
              onValueChange={(value) => {
                setAuthFilter(value as ProviderAuthFilter);
                setCurrentPage(1);
              }}
            >
              <SelectTrigger aria-label="鉴权方式筛选">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {providerAuthFilterOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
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
                      {provider.oauthService && "OAuth · " + serviceNames[provider.oauthService] + " · "}
                      {!provider.oauthService && (provider.apiKeys?.length ?? 0) > 1 ? (provider.apiKeys?.length ?? 0) + " 个 Key · " : ""}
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
                    ...(provider.oauthService ? [{
                      label: "重新授权",
                      icon: ServerCog,
                      run: () => {
                        setRenewing(true);
                        setEditingProvider(provider);
                      },
                    }] : [{
                      label: "复制 API Key",
                      icon: Copy,
                      disabled: !provider.hasApiKey,
                      run: () => void copyProviderKey(provider.id),
                    }]),
                    { label: "删除", icon: Trash2, destructive: true, run: () => void previewDelete(provider) },
                  ]}
                >
                  {catalogLoading?.id === provider.id && (
                    <LoaderCircle className="is-spinning" size={15} aria-label="正在获取模型" />
                  )}
                  {!provider.oauthService && !provider.hasApiKey && <span className="settings-entry__status">缺少密钥</span>}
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
        key={editingProvider === "new" ? "new" : editingProvider?.id ?? "closed"}
        provider={
          editingProvider && editingProvider !== "new"
            ? providers.find((item) => item.id === editingProvider.id) ?? editingProvider
            : editingProvider
        }
        renewing={renewing}
        onOpenChange={(open) => {
          if (!open) {
            authorizedHere.current = false;
            setRenewing(false);
            setEditingProvider(null);
          }
        }}
        onSave={saveProvider}
        login={login}
        onAuthorizing={() => { authorizedHere.current = true; }}
        onFetchModels={(target, apiKeyId) => void fetchModels(target, apiKeyId)}
        onKeysChanged={() => void invalidateAiModelsAndProviders(queryClient)}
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
          <AlertDialog.Content className="dialog-content dialog-content--small settings-confirm">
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

const serviceNames: Record<OAuthService, string> = {
  codex: "Codex", claude: "Claude", antigravity: "Antigravity", xai: "xAI", openrouter: "OpenRouter",
};

function ProviderDialog({
  provider,
  renewing,
  onOpenChange,
  onSave,
  login,
  onAuthorizing,
  onFetchModels,
  onKeysChanged,
}: {
  provider: AiProvider | "new" | null;
  renewing: boolean;
  onOpenChange: (open: boolean) => void;
  login: ReturnType<typeof useSettingsOperation>;
  onAuthorizing: () => void;
  onSave: (
    value: ProviderFormValue,
    modelIds: string[],
    primaryApiKeyLabel: string,
    extraApiKeys: { label: string; apiKey: string }[],
  ) => Promise<void>;
  onFetchModels: (provider: AiProvider, apiKeyId?: string | null) => void;
  onKeysChanged: () => void;
}) {
  const existing = provider && provider !== "new" ? provider : null;
  const creating = provider === "new";
  const [platform, setPlatform] = useState<ProviderPreset>(providerPresets[0]!);
  const drafts = useRef(new Map<ProviderPreset, Omit<ProviderFormValue, "apiKey">>());
  const [showIcon, setShowIcon] = useState(false);
  const probe = useProviderProbe();
  const initial = creating ? platform : providerFormInitialValue(provider);
  const [name, setName] = useState(initial.name);
  const [icon, setIcon] = useState<AiIcon | null>(initial.icon);
  const [baseUrl, setBaseUrl] = useState(initial.baseUrl);
  const [apiFormat, setApiFormat] = useState<AiApiFormat>(initial.apiFormat);
  const [apiKey, setApiKey] = useState("");
  const [primaryApiKeyLabel, setPrimaryApiKeyLabel] = useState("");
  const [extraApiKeys, setExtraApiKeys] = useState<{ id: string; label: string; apiKey: string }[]>([]);
  const [oauth, setOauth] = useState(Boolean(existing?.oauthService));
  const isCustomCreate = creating && !platform.baseUrl;
  const isCustomExisting = Boolean(existing && !existing.oauthService && isCustomProviderBaseUrl(existing.baseUrl));
  const showMultiKeyManager = Boolean(
    existing && !existing.oauthService && (isCustomExisting || (existing.apiKeys?.length ?? 0) > 1),
  );
  const service = existing ? existing.oauthService : platform.service;
  const authorizing = login.pending && oauth && (existing?.id ?? null) === login.entry?.subject;
  const deviceCode = authorizing && login.value?.progress?.kind === "deviceCode" ? login.value.progress.value : "";
  const metadataOnly = Boolean(existing?.oauthService && !renewing);
  const visible = useWorkspaceVisible();
  const available = useQuery({
    queryKey: ["ai", "oauth-services"],
    queryFn: () => commands.availableAiOauthServices(),
    enabled: visible && provider !== null && oauth && !metadataOnly && Boolean(service),
  });
  const needsRegistration = oauth && !metadataOnly && (!service || !available.data?.includes(service));
  const [saving, setSubmitting] = useState(false);
  const submitting = saving || authorizing;
  const [fieldErrors, setFieldErrors] = useState<ProviderFormErrors>({});
  // Only a submitted OAuth flow on an unedited preset or saved provider
  // can reattach through its receipt. Local keys and other drafts stay here.
  const draftEdited = !!apiKey || !!primaryApiKeyLabel || extraApiKeys.length > 0 ||
    name !== initial.name || baseUrl !== initial.baseUrl || apiFormat !== initial.apiFormat ||
    icon?.source !== initial.icon?.source || icon?.value !== initial.icon?.value ||
    [...drafts.current].some(([preset, draft]) =>
      draft.name !== (preset.baseUrl ? preset.name : "") || draft.baseUrl !== preset.baseUrl ||
      draft.apiFormat !== preset.apiFormat || draft.icon?.value !== preset.icon?.value ||
      draft.icon?.source !== preset.icon?.source);
  const attached = provider && (!authorizing || draftEdited || probe.pending || probe.catalog);
  useSettingsResidency(path, saving ? "pending" : attached ? "dirty" : null, !!provider && draftEdited);

  function choosePlatform(next: ProviderPreset) {
    drafts.current.set(platform, { name, icon, baseUrl, apiFormat });
    const draft = drafts.current.get(next) ?? { ...next, name: next.baseUrl ? next.name : "" };
    setPlatform(next);
    setName(draft.name);
    setBaseUrl(draft.baseUrl);
    setApiFormat(draft.apiFormat);
    setIcon(draft.icon);
    setShowIcon(false);
    setApiKey("");
    setPrimaryApiKeyLabel("");
    setExtraApiKeys([]);
    setFieldErrors({});
    setOauth(false);
    probe.clear();
  }

  function testConnection() {
    const errors = validateProviderForm({ name, baseUrl, apiFormat, apiKey, icon }, true);
    // Catalog access requires only the endpoint and credentials.
    delete errors.name;
    setFieldErrors(errors);
    if (!Object.keys(errors).length) void runWorkspaceOperation(path, () => probe.test({ baseUrl: baseUrl.trim(), apiFormat, apiKey }));
  }

  const handleOpenChange = (open: boolean) => {
    if (!open && saving) return;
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

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (submitting || probe.pending || (login.pending && oauth && !metadataOnly) || needsRegistration) return;
    if (oauth && !metadataOnly) {
      if (!service) return;
      if (!name.trim()) {
        setFieldErrors({ name: "请填写供应商名称" });
        return;
      }
      onAuthorizing();
      setFieldErrors({});
      await login.start({
        kind: "providerLogin",
        request: { sessionId: crypto.randomUUID(), providerId: existing?.id ?? null, service, name: name.trim(), icon },
      }, existing?.id ?? null);
      return;
    }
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
    const extraPayload: { label: string; apiKey: string }[] = [];
    if (isCustomCreate) {
      for (const entry of extraApiKeys) {
        if (!entry.label.trim() && !entry.apiKey.trim()) continue;
        if (!entry.label.trim() || !entry.apiKey.trim()) {
          toast.error("附加 API Key 需同时填写名称和密钥");
          return;
        }
        extraPayload.push({ label: entry.label.trim(), apiKey: entry.apiKey });
      }
    }
    setSubmitting(true);
    setFieldErrors({});
    try {
      await onSave(
        value,
        probe.catalog ? [...probe.selected] : [],
        isCustomCreate ? primaryApiKeyLabel : "",
        extraPayload,
      );
      setApiKey("");
      setPrimaryApiKeyLabel("");
      setExtraApiKeys([]);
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
        <Dialog.Content
          className="dialog-content dialog-content--small provider-dialog"
          data-create={creating}
          data-catalog={!!probe.catalog}
        >
          <form noValidate onSubmit={(event) => void submit(event)}>
            <div className="dialog-heading">
              <div>
                <Dialog.Title>{renewing ? "重新授权" : existing ? "编辑供应商" : "新增模型供应商"}</Dialog.Title>
                <Dialog.Description className={creating ? "sr-only" : undefined}>
                  {metadataOnly
                    ? "更改名称或图标不会替换已保存的授权。"
                    : oauth
                      ? "授权成功后保存供应商并自动获取模型。"
                      : "系统按根地址和所选协议固定拼接模型列表与生成端点。"}
                </Dialog.Description>
              </div>
              <DialogCloseButton aria-label="关闭" title="关闭" disabled={submitting && (!oauth || metadataOnly)} />
            </div>
            <div className="provider-body settings-editor">
              <div className="settings-form-grid provider-fields">
                {creating && (
                  <ProviderPlatforms active={platform} icon={icon} disabled={submitting} onChange={choosePlatform} />
                )}
                <Tabs.Root
                  className="provider-tabs"
                  value={oauth ? "oauth" : "key"}
                  onValueChange={(value) => {
                    setApiKey("");
                    setFieldErrors({});
                    probe.clear();
                    setOauth(value === "oauth" && Boolean(service));
                    if (value === "oauth" && service && !name.trim()) setName(serviceNames[service]);
                  }}
                >
                  {creating && service && (
                    <div className="provider-auth">
                      <strong>账号类型</strong>
                      <Tabs.List className="provider-auth-options" aria-label="鉴权方式">
                        <Tabs.Trigger value="key" disabled={submitting}>
                          <KeyRound size={18} /> API Key
                        </Tabs.Trigger>
                        <Tabs.Trigger value="oauth" disabled={submitting}>
                          <ShieldCheck size={18} /> OAuth{" "}
                          <small>{serviceNames[service]}</small>
                        </Tabs.Trigger>
                      </Tabs.List>
                    </div>
                  )}
                  <div className={creating && !oauth ? "field-label" : "field-label settings-form-grid__wide"}>
                    <label className="field-label__text" htmlFor="provider-name">
                      供应商名称
                      <span className="field-required" aria-hidden="true">
                        *
                      </span>
                    </label>
                    <div className="provider-name-control">
                      {creating && (
                        <button
                          type="button"
                          title="设置供应商图标"
                          aria-label="设置供应商图标"
                          aria-expanded={showIcon}
                          disabled={submitting}
                          onClick={() => setShowIcon(!showIcon)}
                        >
                          {icon ? <AiEntityIcon icon={icon} kind="provider" size={18} /> : <Plus size={16} />}
                          <ChevronDown size={13} />
                        </button>
                      )}
                      <input
                        aria-describedby={fieldErrors.name ? "provider-name-error" : undefined}
                        aria-invalid={Boolean(fieldErrors.name)}
                        aria-required="true"
                        autoFocus
                        className="settings-field-control"
                        id="provider-name"
                        disabled={submitting}
                        maxLength={80}
                        value={name}
                        onChange={(event) => {
                          setName(event.target.value);
                          clearFieldError("name");
                        }}
                      />
                    </div>
                    {fieldErrors.name && (
                      <small className="field-error" id="provider-name-error" role="alert">
                        {fieldErrors.name}
                      </small>
                    )}
                  </div>
                  {!oauth && (
                    <div className={creating ? "field-label" : "field-label settings-form-grid__wide"}>
                      <span className="field-label__text">
                        接口协议
                        <span className="field-required" aria-hidden="true">
                          *
                        </span>
                      </span>
                      <Select
                        disabled={submitting}
                        value={apiFormat}
                        onValueChange={(value) => {
                          probe.clear();
                          setApiFormat(value as AiApiFormat);
                        }}
                      >
                        <SelectTrigger aria-label="API 格式" aria-required="true" className="w-full">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          {providerApiFormatOptions.map((option) => (
                            <SelectItem key={option.value} value={option.value}>
                              {option.label}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>
                  )}
                  {(!creating || showIcon) && <AiIconField label="供应商图标" value={icon} onChange={setIcon} />}
                  <Tabs.Content
                    value="oauth"
                    className="settings-form-grid settings-form-grid__wide settings-inline-panel"
                  >
                    <small className="settings-form-grid__wide">
                      {metadataOnly || !service
                        ? existing?.baseUrl
                        : available.isError
                          ? "无法读取授权服务状态，请重新打开弹窗。"
                          : available.isPending
                            ? "正在检查本机授权支持…"
                            : needsRegistration
                              ? service === "antigravity"
                                ? "当前 Windows 账户无法读取 Google 桌面客户端注册，请检查本机加密配置。"
                                : "当前版本缺少 " + serviceNames[service] + " 授权应用注册，暂时无法登录。"
                              : service === "xai"
                                ? "使用 Grok CLI 公开客户端在浏览器登录 xAI。请核对设备码后再确认，授权凭据由当前 Windows 用户加密保存。"
                                : service === "antigravity"
                                  ? "在系统浏览器登录 Google。授权将请求 Google Cloud 数据读写和管理权限及离线访问，请核对同意页。登录后还需验证 Antigravity 项目与模型权限。"
                                  : "使用系统默认浏览器登录 " +
                                    serviceNames[service] +
                                    "。授权凭据由当前 Windows 用户加密保存，模型调用可能产生费用。"}
                    </small>
                    {submitting && (
                      <strong className="settings-form-grid__wide" role="status">
                        {deviceCode ? "请核对设备码 " + deviceCode : "正在请求授权，请在系统浏览器中完成登录…"}
                      </strong>
                    )}
                  </Tabs.Content>
                  <Tabs.Content
                    value="key"
                    className="settings-form-grid settings-form-grid__wide settings-inline-panel"
                  >
                    <div className="field-label settings-form-grid__wide provider-url-field">
                      <label className="field-label__text" htmlFor="provider-base-url">
                        API 根地址
                        <span className="field-required" aria-hidden="true">
                          *
                        </span>
                      </label>
                      {creating && platform.docs && (
                        <button
                          type="button"
                          className="provider-docs"
                          onClick={() =>
                            void commandData(commands.openAiMessageLink(platform.docs)).catch((error) =>
                              toast.error(errorMessage(error)),
                            )
                          }
                        >
                          官方文档
                        </button>
                      )}
                      <div className="provider-url">
                        <input
                          disabled={submitting}
                          aria-describedby={
                            fieldErrors.baseUrl
                              ? "provider-base-url-hint provider-base-url-error"
                              : "provider-base-url-hint"
                          }
                          aria-invalid={Boolean(fieldErrors.baseUrl)}
                          aria-required="true"
                          className="settings-field-control"
                          id="provider-base-url"
                          maxLength={2048}
                          placeholder="https://api.example.com/v1"
                          type="url"
                          value={baseUrl}
                          onChange={(event) => {
                            probe.clear();
                            setBaseUrl(event.target.value);
                            clearFieldError("baseUrl");
                          }}
                        />
                        {creating && platform.baseUrl && platform.baseUrl !== baseUrl && (
                          <button
                            type="button"
                            className="settings-icon"
                            disabled={submitting}
                            title="恢复官方地址"
                            aria-label="恢复官方地址"
                            onClick={() => {
                              probe.clear();
                              setBaseUrl(platform.baseUrl);
                              clearFieldError("baseUrl");
                            }}
                          >
                            <RotateCcw size={15} />
                          </button>
                        )}
                        {creating && (
                          <button
                            type="button"
                            className="settings-icon"
                            disabled={!baseUrl.trim()}
                            title="复制地址"
                            aria-label="复制地址"
                            onClick={() =>
                              void navigator.clipboard.writeText(baseUrl.trim()).then(
                                () => toast.success("地址已复制"),
                                () => toast.error("复制失败"),
                              )
                            }
                          >
                            <Copy size={15} />
                          </button>
                        )}
                      </div>
                      <small id="provider-base-url-hint">
                        {apiFormat === "gemini"
                          ? "例如 https://generativelanguage.googleapis.com/v1beta，自动拼接 /models 和模型 ID。"
                          : apiFormat === "anthropicMessages"
                            ? "Anthropic 根地址须包含版本；DeepSeek 请填 https://api.deepseek.com/anthropic/v1。"
                            : "仅允许 HTTPS；localhost/回环地址可使用 HTTP。"}
                      </small>
                      {fieldErrors.baseUrl && (
                        <small className="field-error" id="provider-base-url-error" role="alert">
                          {fieldErrors.baseUrl}
                        </small>
                      )}
                    </div>
                    {showMultiKeyManager && existing ? (
                      <div className="field-label settings-form-grid__wide">
                        <ProviderApiKeysSection
                          provider={existing}
                          allowAdd={isCustomExisting}
                          disabled={submitting}
                          onFetchModels={onFetchModels}
                          onChanged={onKeysChanged}
                        />
                      </div>
                    ) : (
                    <div className="field-label settings-form-grid__wide">
                      <div className="provider-api-keys__draft-header">
                        <label className="field-label__text" htmlFor="provider-api-key">
                          API Key
                          {!existing && (
                            <span className="field-required" aria-hidden="true">
                              *
                            </span>
                          )}
                        </label>
                        {isCustomCreate && (
                          <Button
                            className="settings-action settings-action--quiet"
                            disabled={submitting}
                            nativeType="button"
                            size="small"
                            onClick={() =>
                              setExtraApiKeys((current) => [
                                ...current,
                                { id: crypto.randomUUID(), label: `Key ${current.length + 2}`, apiKey: "" },
                              ])
                            }
                          >
                            <Plus size={13} aria-hidden="true" />
                            添加更多 Key
                          </Button>
                        )}
                      </div>
                      {isCustomCreate && extraApiKeys.length > 0 && (
                        <input
                          aria-label="默认 API Key 名称"
                          className="settings-field-control"
                          disabled={submitting}
                          maxLength={80}
                          placeholder="默认 Key 名称（留空使用“默认 Key”）"
                          value={primaryApiKeyLabel}
                          onChange={(event) => setPrimaryApiKeyLabel(event.target.value)}
                        />
                      )}
                      <SecretField
                        key={existing?.id ?? platform.name}
                        label="API Key"
                        saved={existing?.hasApiKey ? { type: "provider", providerId: existing.id, apiKeyId: null } : undefined}
                        aria-describedby={
                          fieldErrors.apiKey ? "provider-api-key-hint provider-api-key-error" : "provider-api-key-hint"
                        }
                        aria-invalid={Boolean(fieldErrors.apiKey)}
                        aria-required={!existing}
                        id="provider-api-key"
                        maxLength={16384}
                        disabled={submitting}
                        value={apiKey}
                        onChange={(event) => {
                          probe.clear();
                          setApiKey(event.target.value);
                          clearFieldError("apiKey");
                        }}
                      />
                      <small id="provider-api-key-hint">
                        {existing
                          ? "留空保留当前密钥，输入新值可替换。"
                          : isCustomCreate
                            ? "自定义供应商支持配置多个 API Key，密钥使用 Windows 当前用户安全保护。"
                            : "密钥使用 Windows 当前用户安全保护。"}
                      </small>
                      {fieldErrors.apiKey && (
                        <small className="field-error" id="provider-api-key-error" role="alert">
                          {fieldErrors.apiKey}
                        </small>
                      )}
                      {isCustomCreate && extraApiKeys.length > 0 && (
                        <div className="provider-api-keys__draft-list">
                          {extraApiKeys.map((entry, index) => (
                            <div className="provider-api-keys__draft-row" key={entry.id}>
                              <input
                                aria-label={`附加 API Key ${index + 1} 名称`}
                                className="settings-field-control"
                                disabled={submitting}
                                maxLength={80}
                                placeholder={`Key ${index + 2} 名称`}
                                value={entry.label}
                                onChange={(event) => {
                                  const nextLabel = event.target.value;
                                  setExtraApiKeys((current) =>
                                    current.map((item) =>
                                      item.id === entry.id ? { ...item, label: nextLabel } : item,
                                    ),
                                  );
                                }}
                              />
                              <SecretField
                                aria-label={`附加 API Key ${index + 1} 密钥`}
                                disabled={submitting}
                                label="API Key"
                                maxLength={16384}
                                placeholder="输入附加 API Key"
                                value={entry.apiKey}
                                onChange={(event) => {
                                  const nextKey = event.target.value;
                                  setExtraApiKeys((current) =>
                                    current.map((item) =>
                                      item.id === entry.id ? { ...item, apiKey: nextKey } : item,
                                    ),
                                  );
                                }}
                              />
                              <Button
                                aria-label={`移除附加 API Key ${index + 1}`}
                                className="settings-action settings-action--delete"
                                disabled={submitting}
                                nativeType="button"
                                size="small"
                                onClick={() =>
                                  setExtraApiKeys((current) => current.filter((item) => item.id !== entry.id))
                                }
                              >
                                <Trash2 size={13} aria-hidden="true" />
                              </Button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                    )}
                  </Tabs.Content>
                </Tabs.Root>
              </div>
              {probe.catalog && <ProviderCatalog probe={probe} icon={icon} disabled={submitting || probe.pending} />}
            </div>
            <div className="dialog-actions">
              {creating && !oauth && (
                <div className="provider-test">
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={probe.pending || submitting}
                    nativeType="button"
                    onClick={testConnection}
                  >
                    {probe.pending ? <LoaderCircle className="is-spinning" size={15} /> : <Plug size={15} />}
                    {probe.pending ? "连接中" : "测试连接"}
                  </Button>
                  <span role="status">
                    {probe.pending ? (
                      "正在获取模型列表…"
                    ) : probe.error ? (
                      <span role="alert">{probe.error}</span>
                    ) : (
                      probe.catalog && (
                        <>
                          <CheckCircle2 size={15} />
                          连接成功
                        </>
                      )
                    )}
                  </span>
                </div>
              )}
              {authorizing ? (
                <Button className="settings-action settings-action--quiet" nativeType="button"
                  disabled={login.cancelling} onClick={() => void login.cancel()}>取消授权</Button>
              ) : (
                <Dialog.Close className="el-button settings-action settings-action--quiet" disabled={saving}>取消</Dialog.Close>
              )}
              <Button
                className="settings-action settings-action--primary"
                disabled={submitting || probe.pending || (login.pending && oauth && !metadataOnly) || needsRegistration}
                nativeType="submit"
              >
                {submitting && <LoaderCircle className="is-spinning" size={14} />}
                {renewing
                  ? "重新授权并保存"
                  : oauth && !metadataOnly
                    ? "在浏览器授权并保存"
                    : probe.selected.size
                      ? `保存并添加 (${probe.selected.size})`
                      : "保存"}
              </Button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function ProviderApiKeysSection({
  provider,
  allowAdd,
  disabled,
  onFetchModels,
  onChanged,
}: {
  provider: AiProvider;
  allowAdd: boolean;
  disabled: boolean;
  onFetchModels: (provider: AiProvider, apiKeyId?: string | null) => void;
  onChanged: () => void;
}) {
  const [newLabel, setNewLabel] = useState("");
  const [newApiKey, setNewApiKey] = useState("");
  const [adding, setAdding] = useState(false);

  const addKey = async () => {
    const label = newLabel.trim();
    if (!label || !newApiKey.trim()) {
      toast.error("请输入 API Key 名称和密钥");
      return;
    }
    setAdding(true);
    try {
      await commandData(
        commands.createAiProviderApiKey({
          providerId: provider.id,
          label,
          apiKey: newApiKey,
        }),
      );
      setNewLabel("");
      setNewApiKey("");
      onChanged();
      showSaveSuccessToast("已添加 API Key");
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setAdding(false);
    }
  };

  const apiKeys = provider.apiKeys ?? [];
  return (
    <div className="provider-api-keys">
      <div className="provider-api-keys__header">
        <span className="field-label__text">API Key 管理（共 {apiKeys.length} 个）</span>
        <small>
          {allowAdd
            ? "不同 Key 获取的模型会合并到同一供应商下，并自动绑定各自 Key。"
            : "仅自定义供应商支持新增多个 API Key；已有 Key 仍可管理或移除。"}
        </small>
      </div>
      <div className="provider-api-keys__list">
        {apiKeys.map((entry) => (
          <ProviderApiKeyRow
            key={entry.id}
            provider={provider}
            entry={entry}
            canDelete={apiKeys.length > 1}
            disabled={disabled || adding}
            onFetchModels={() => onFetchModels(provider, entry.id)}
            onChanged={onChanged}
          />
        ))}
      </div>
      {allowAdd && (
      <div className="provider-api-keys__add">
        <input
          aria-label="新增 API Key 名称"
          className="settings-field-control"
          disabled={disabled || adding}
          maxLength={80}
          placeholder="Key 名称（如：备用 / 按量）"
          value={newLabel}
          onChange={(event) => setNewLabel(event.target.value)}
        />
        <SecretField
          aria-label="新增 API Key 密钥"
          disabled={disabled || adding}
          label="API Key"
          maxLength={16384}
          placeholder="输入新的 API Key"
          value={newApiKey}
          onChange={(event) => setNewApiKey(event.target.value)}
        />
        <Button
          className="settings-action settings-action--quiet"
          disabled={disabled || adding}
          nativeType="button"
          onClick={() => void addKey()}
        >
          {adding ? <LoaderCircle className="is-spinning" size={14} /> : <Plus size={14} />}
          添加
        </Button>
      </div>
      )}
    </div>
  );
}

function ProviderApiKeyRow({
  provider,
  entry,
  canDelete,
  disabled,
  onFetchModels,
  onChanged,
}: {
  provider: AiProvider;
  entry: AiProviderApiKey;
  canDelete: boolean;
  disabled: boolean;
  onFetchModels: () => void;
  onChanged: () => void;
}) {
  const [label, setLabel] = useState(entry.label);
  const [apiKey, setApiKey] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setLabel(entry.label);
  }, [entry.label]);

  const dirty = label.trim() !== entry.label || apiKey.length > 0;

  const save = async () => {
    const trimmed = label.trim();
    if (!trimmed) {
      toast.error("请输入 API Key 名称");
      return;
    }
    setBusy(true);
    try {
      await commandData(
        commands.updateAiProviderApiKey({
          id: entry.id,
          providerId: provider.id,
          label: trimmed,
          apiKeyChange: apiKey ? { type: "replace", value: apiKey } : { type: "unchanged" },
        }),
      );
      setApiKey("");
      onChanged();
      showSaveSuccessToast("API Key 已保存");
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!canDelete) return;
    setBusy(true);
    try {
      await commandData(
        commands.deleteAiProviderApiKey({
          id: entry.id,
          providerId: provider.id,
        }),
      );
      onChanged();
      showSaveSuccessToast(entry.modelCount ? `已删除 Key，${entry.modelCount} 个模型已回退到默认 Key` : "已删除 API Key");
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="provider-api-keys__row">
      <div className="provider-api-keys__row-meta">
        <input
          aria-label={`API Key 名称：${entry.label}`}
          className="settings-field-control"
          disabled={disabled || busy}
          maxLength={80}
          value={label}
          onChange={(event) => setLabel(event.target.value)}
        />
        <span className="provider-api-keys__count">{entry.modelCount} 个模型</span>
      </div>
      <div className="provider-api-keys__row-secret">
        <SecretField
          aria-label={`API Key：${entry.label}`}
          disabled={disabled || busy}
          label="API Key"
          maxLength={16384}
          saved={{ type: "provider", providerId: provider.id, apiKeyId: entry.id }}
          value={apiKey}
          onChange={(event) => setApiKey(event.target.value)}
        />
        <div className="provider-api-keys__row-actions">
          <Button
            className="settings-action settings-action--quiet"
            disabled={disabled || busy}
            nativeType="button"
            size="small"
            onClick={onFetchModels}
          >
            <Download size={13} aria-hidden="true" />
            获取模型
          </Button>
          {dirty && (
            <Button
              className="settings-action settings-action--primary"
              disabled={disabled || busy}
              nativeType="button"
              size="small"
              onClick={() => void save()}
            >
              {busy ? <LoaderCircle className="is-spinning" size={13} /> : "保存"}
            </Button>
          )}
          <Button
            aria-label={`删除 API Key：${entry.label}`}
            className="settings-action settings-action--delete"
            disabled={disabled || busy || !canDelete}
            nativeType="button"
            size="small"
            title={canDelete ? "删除此 API Key" : "至少保留一个 API Key"}
            onClick={() => void remove()}
          >
            <Trash2 size={13} aria-hidden="true" />
          </Button>
        </div>
      </div>
    </div>
  );
}
