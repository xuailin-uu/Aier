import { useSettingsOperation } from "../../lib/settings-operation";
import { useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { SettingsServiceIcon } from "./SettingsServiceIcon";
import { toast } from "sonner";
import { Fragment, useRef, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleAlert, LoaderCircle, Save, SearchCheck, Trash2 } from "lucide-react";

import "element-theme-default/lib/button.css";

import {
  ElementButton as Button,
  ConfirmDialog,
  SettingsEditor,
  SecretField,
  SettingsEntry,
  SettingsGroup,
  SettingsNumberRow,
  SettingsRow,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  showSaveSuccessToast,
  Switch,
} from "../../components/ui";
import {
  commands,
  type FirecrawlTestResult,
  type WebSearchProviderConfig,
  type WebSearchProviderKind,
  type WebSearchProviderTestResult,
  type WebSearchSettings,
  type WebSearchTestStatus,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  apiKeyChangeForDraft,
  canEnableProvider,
  eligibleDefaultProviders,
  parseBoundedInteger,
  providerLabel,
  providerRequiresApiKey,
  webSearchProviderMetadata,
} from "./web-search-form";

const webSearchSettingsQueryKey = ["ai", "web-search-settings"] as const;
const noDefaultProviderValue = "none";

function setNotice({ kind, message }: { kind: "error" | "success"; message: string }) {
  toast[kind](message);
}

type GeneralDraft = {
  defaultProvider: WebSearchProviderKind | typeof noDefaultProviderValue;
  resultLimit: string;
  searchTimeoutMs: string;
};

type FirecrawlDraft = {
  concurrency: string;
  scrapeTimeoutMs: string;
  maxSourcesForLlm: string;
};

function generalDraftFrom(settings: WebSearchSettings): GeneralDraft {
  return {
    defaultProvider: settings.defaultProvider ?? noDefaultProviderValue,
    resultLimit: String(settings.resultLimit),
    searchTimeoutMs: String(settings.searchTimeoutMs),
  };
}

function firecrawlDraftFrom(settings: WebSearchSettings): FirecrawlDraft {
  return {
    concurrency: String(settings.firecrawl.concurrency),
    scrapeTimeoutMs: String(settings.firecrawl.scrapeTimeoutMs),
    maxSourcesForLlm: String(settings.maxSourcesForLlm),
  };
}

function testStatusLabel(status: WebSearchTestStatus): string {
  switch (status) {
    case "success":
      return "测试成功";
    case "failed":
      return "测试失败";
    case "untested":
      return "尚未测试";
  }
}

function testedAtLabel(value: string | null): string {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return ` · ${new Intl.DateTimeFormat("zh-CN", {
    dateStyle: "short",
    timeStyle: "short",
  }).format(date)}`;
}

export function WebSearchSettingsPage() {
  const queryClient = useQueryClient();
  const visible = useWorkspaceVisible();
  const settingsQuery = useQuery({
    enabled: visible,
    queryKey: webSearchSettingsQueryKey,
    queryFn: () => commandData(commands.getWebSearchSettings()),
  });
  const [editedFirecrawl, setFirecrawlDraft] = useState<FirecrawlDraft | null>(null);
  const [editor, setEditor] = useState<WebSearchProviderKind | "firecrawl" | null>(null);
  const [clearing, setClearing] = useState<WebSearchProviderKind | "firecrawl" | null>(null);
  const keyInput = useRef<HTMLInputElement>(null);
  const [hasDraftKey, setHasDraftKey] = useState(false);
  const updateDraftKey = (value: string) => {
    previewVersion.current++;
    setHasDraftKey(Boolean(value.trim()));
    if (editor === "firecrawl") setFirecrawlPreview(null);
    else setProviderPreview(null);
  };
  const closeEditor = () => {
    previewVersion.current++;
    setEditor(null);
    setFirecrawlDraft(null);
    setHasDraftKey(false);
    setProviderPreview(null);
    setFirecrawlPreview(null);
  };
  const [localAction, setBusyAction] = useState<string | null>(null);
  const [editingLimit, setEditingLimit] = useState(false);
  const [editingTimeout, setEditingTimeout] = useState(false);
  const [providerPreview, setProviderPreview] = useState<WebSearchProviderTestResult | null>(null);
  const [firecrawlPreview, setFirecrawlPreview] = useState<FirecrawlTestResult | null>(null);

  const previewVersion = useRef(0);
  const testedVersion = useRef<number | null>(null);
  const testingDraft = useRef(false);
  const probe = useSettingsOperation("/settings/ai/web-search", ["searchTest", "firecrawlTest"], ({ result, error }) => {
    if (!testingDraft.current) void queryClient.invalidateQueries({ queryKey: webSearchSettingsQueryKey });
    if (error) { toast.error(error.message); return; }
    // Never attach an old probe to credentials edited while it was running.
    const unchanged = previewVersion.current === testedVersion.current;
    if (result?.kind === "searchTest") {
      if (unchanged) setProviderPreview(result.value);
      toast.success(`${providerLabel(result.value.provider)} 测试成功，耗时 ${result.value.latencyMs}ms。`);
    } else if (result?.kind === "firecrawlTest") {
      if (unchanged) setFirecrawlPreview(result.value);
      toast.success(`Firecrawl 测试成功，耗时 ${result.value.latencyMs}ms。`);
    }
  });
  const busyAction = localAction ?? (probe.pending
    ? probe.entry?.kind === "firecrawlTest" ? "test-firecrawl" : "test-" + (probe.entry?.target?.value ?? "")
    : null);
  useSettingsResidency("/settings/ai/web-search",
    localAction ? "pending" : editor || clearing || editedFirecrawl || hasDraftKey || editingLimit || editingTimeout ? "dirty" : "clean", !!editedFirecrawl || hasDraftKey || editingLimit || editingTimeout);
  const settings = settingsQuery.data;
  const generalDraft = settings && generalDraftFrom(settings);
  const firecrawlDraft = editedFirecrawl ?? (settings && firecrawlDraftFrom(settings));
  const eligibleProviders = useMemo(
    () => eligibleDefaultProviders(settings?.providers ?? []),
    [settings?.providers],
  );
  const firecrawlStatus = firecrawlPreview ? "success" : hasDraftKey ? "untested" : settings?.firecrawl.testStatus ?? "untested";
  const firecrawlRangeState = firecrawlDraft
    ? {
        concurrencyInvalid: parseBoundedInteger(firecrawlDraft.concurrency, 1, 10) === null,
        scrapeTimeoutInvalid: parseBoundedInteger(firecrawlDraft.scrapeTimeoutMs, 1_000, 60_000) === null,
        maxSourcesInvalid: parseBoundedInteger(firecrawlDraft.maxSourcesForLlm, 1, 20) === null,
      }
    : null;

  const applySettings = (nextSettings: WebSearchSettings) => {
    queryClient.setQueryData(webSearchSettingsQueryKey, nextSettings);
  };

  const runAction = async (action: string, operation: () => Promise<void>, refreshAfter = false) => {
    if (busyAction) return false;
    setBusyAction(action);
    try {
      await operation();
      return true;
    } catch (error) {
      setNotice({ kind: "error", message: errorMessage(error) });
      return false;
    } finally {
      if (refreshAfter) {
        await queryClient.invalidateQueries({ queryKey: webSearchSettingsQueryKey });
      }
      setBusyAction(null);
    }
  };

  const saveGeneralSettings = async (generalDraft: GeneralDraft) => {
    const resultLimit = parseBoundedInteger(generalDraft.resultLimit, 1, 20);
    const searchTimeoutMs = parseBoundedInteger(generalDraft.searchTimeoutMs, 1_000, 60_000);
    if (resultLimit === null || searchTimeoutMs === null) {
      setNotice({
        kind: "error",
        message: "请检查保留结果数（1–20）和搜索超时（1000–60000ms）。",
      });
      return false;
    }
    return runAction("save-general", async () => {
      const nextSettings = await commandData(
        commands.updateWebSearchPreferences({
          defaultProvider:
            generalDraft.defaultProvider === noDefaultProviderValue ? null : generalDraft.defaultProvider,
          resultLimit,
          searchTimeoutMs,
        }),
      );
      applySettings(nextSettings);
    });
  };

  const updateProvider = async (
    provider: WebSearchProviderConfig,
    enabled: boolean,
    apiKeyChange: ReturnType<typeof apiKeyChangeForDraft> | { type: "clear" },
    successMessage: string,
    saveFeedback = false,
  ) => {
    await runAction(`update-${provider.provider}`, async () => {
      const nextSettings = await commandData(
        commands.updateWebSearchProvider({
          provider: provider.provider,
          enabled,
          apiKeyChange,
        }),
      );
      applySettings(nextSettings);
      if (saveFeedback) closeEditor();
      if (apiKeyChange.type === "clear") setClearing(null);
      setProviderPreview((preview) => (preview?.provider === provider.provider ? null : preview));
      if (saveFeedback) showSaveSuccessToast(successMessage);
      else setNotice({ kind: "success", message: successMessage });
    });
  };

  const saveProvider = async (provider: WebSearchProviderConfig) => {
    const apiKeyChange = apiKeyChangeForDraft(keyInput.current?.value ?? "");
    await updateProvider(
      provider,
      provider.enabled,
      apiKeyChange,
      `${providerLabel(provider.provider)} 配置已保存。`,
      true,
    );
  };

  const toggleProvider = async (provider: WebSearchProviderConfig, enabled: boolean) => {
    await updateProvider(
      provider,
      enabled,
      { type: "unchanged" },
      enabled ? `${providerLabel(provider.provider)} 已启用。` : `${providerLabel(provider.provider)} 已停用。`,
    );
  };

  const clearProviderKey = async (provider: WebSearchProviderConfig) => {
    await updateProvider(
      provider,
      false,
      { type: "clear" },
      `${providerLabel(provider.provider)} API Key 已清除。`,
    );
  };

  const testProvider = async (provider: WebSearchProviderConfig, useDraft = false) => {
    const apiKey = useDraft ? keyInput.current?.value.trim() || null : null;
    setProviderPreview(null);
    if (busyAction) return;
    testedVersion.current = previewVersion.current;
    testingDraft.current = !!apiKey;
    await probe.start({ kind: "searchTest", request: { provider: provider.provider, apiKey } });
  };

  const parseFirecrawlDraft = () => {
    if (!firecrawlDraft) return null;
    const concurrency = parseBoundedInteger(firecrawlDraft.concurrency, 1, 10);
    const scrapeTimeoutMs = parseBoundedInteger(firecrawlDraft.scrapeTimeoutMs, 1_000, 60_000);
    const maxSourcesForLlm = parseBoundedInteger(firecrawlDraft.maxSourcesForLlm, 1, 20);
    if (concurrency === null || scrapeTimeoutMs === null || maxSourcesForLlm === null) {
      setNotice({
        kind: "error",
        message: "请检查解析并发数（1–10）、解析超时（1000–60000ms）和最大来源数（1–20）。",
      });
      return null;
    }
    return { concurrency, scrapeTimeoutMs, maxSourcesForLlm };
  };

  const updateFirecrawl = async (
    enabled: boolean,
    apiKeyChange: ReturnType<typeof apiKeyChangeForDraft> | { type: "clear" },
    values: { concurrency: number; scrapeTimeoutMs: number; maxSourcesForLlm: number },
    successMessage: string,
    saveFeedback = false,
  ) => {
    await runAction("update-firecrawl", async () => {
      const nextSettings = await commandData(
        commands.updateFirecrawlConfig({ enabled, apiKeyChange, ...values }),
      );
      applySettings(nextSettings);
      if (saveFeedback) closeEditor();
      if (apiKeyChange.type === "clear") setClearing(null);
      if (apiKeyChange.type !== "unchanged") setFirecrawlPreview(null);
      if (saveFeedback) showSaveSuccessToast(successMessage);
      else setNotice({ kind: "success", message: successMessage });
    });
  };

  const saveFirecrawl = async () => {
    if (!settings) return;
    const values = parseFirecrawlDraft();
    if (!values) return;
    const apiKeyChange = apiKeyChangeForDraft(keyInput.current?.value ?? "");
    await updateFirecrawl(settings.firecrawl.enabled, apiKeyChange, values, "Firecrawl 配置已保存。", true);
  };

  const toggleFirecrawl = async (enabled: boolean) => {
    if (!settings) return;
    await updateFirecrawl(
      enabled,
      { type: "unchanged" },
      {
        concurrency: settings.firecrawl.concurrency,
        scrapeTimeoutMs: settings.firecrawl.scrapeTimeoutMs,
        maxSourcesForLlm: settings.maxSourcesForLlm,
      },
      enabled ? "Firecrawl 正文解析已启用。" : "Firecrawl 正文解析已停用。",
    );
  };

  const clearFirecrawlKey = async () => {
    if (!settings) return;
    await updateFirecrawl(
      false,
      { type: "clear" },
      {
        concurrency: settings.firecrawl.concurrency,
        scrapeTimeoutMs: settings.firecrawl.scrapeTimeoutMs,
        maxSourcesForLlm: settings.maxSourcesForLlm,
      },
      "Firecrawl API Key 已清除。",
    );
  };

  const testFirecrawl = async (useDraft = false) => {
    const apiKey = useDraft ? keyInput.current?.value.trim() || null : null;
    const draftTimeout = useDraft && firecrawlDraft
      ? parseBoundedInteger(firecrawlDraft.scrapeTimeoutMs, 1_000, 60_000) : null;
    if (useDraft && draftTimeout === null) {
      setNotice({ kind: "error", message: "请检查解析超时（1000–60000ms）。" });
      return;
    }
    const request = draftTimeout !== null && (apiKey !== null || draftTimeout !== settings?.firecrawl.scrapeTimeoutMs)
      ? { apiKey, scrapeTimeoutMs: draftTimeout } : null;
    setFirecrawlPreview(null);
    if (busyAction) return;
    testedVersion.current = previewVersion.current;
    testingDraft.current = !!request;
    await probe.start({ kind: "firecrawlTest", request });
  };

  return (
    <section className="ai-settings web-search-settings" aria-labelledby="web-search-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="web-search-heading">联网搜索</h2>
          <p>配置单一默认搜索引擎与可选正文解析；不会聚合多个供应商的结果。</p>
        </div>
      </header>

      {settingsQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取联网搜索配置…
        </div>
      ) : settingsQuery.isError ? (
        <div className="settings-state settings-state--error">
          {errorMessage(settingsQuery.error)}
          <Button className="settings-action" size="small" disabled={settingsQuery.isFetching} onClick={() => void settingsQuery.refetch()}>
            重新加载
          </Button>
        </div>
      ) : settings && generalDraft && firecrawlDraft ? (
        <>
          <SettingsGroup title="搜索偏好">
            <SettingsRow title="默认搜索引擎" description="可选择已启用的供应商。需要 API Key 的供应商须先通过测试。">
              <Select
                value={generalDraft.defaultProvider}
                disabled={!!busyAction}
                onValueChange={(value) =>
                  void saveGeneralSettings({
                    ...generalDraft,
                    defaultProvider: value as GeneralDraft["defaultProvider"],
                  })
                }
              >
                <SelectTrigger className="web-search-select" aria-label="默认搜索引擎">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={noDefaultProviderValue}>暂不选择</SelectItem>
                  {eligibleProviders.map((provider) => (
                    <SelectItem key={provider.provider} value={provider.provider}>
                      <span className="settings-service-label">
                        <SettingsServiceIcon service={provider.provider} size={16} />
                        {providerLabel(provider.provider)}
                      </span>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </SettingsRow>
            <SettingsNumberRow
              onDraftChange={setEditingLimit}
              title="保留结果数"
              description="每次搜索保留 1 到 20 条结果。"
              disabled={!!busyAction}
              min={1}
              max={20}
              value={settings.resultLimit}
              onCommit={(resultLimit) => saveGeneralSettings({ ...generalDraft, resultLimit })}
            />
            <SettingsNumberRow
              onDraftChange={setEditingTimeout}
              title="搜索超时（毫秒）"
              description="范围为 1,000 到 60,000。"
              disabled={!!busyAction}
              min={1000}
              max={60000}
              value={settings.searchTimeoutMs}
              onCommit={(searchTimeoutMs) => saveGeneralSettings({ ...generalDraft, searchTimeoutMs })}
            />
          </SettingsGroup>
          <SettingsGroup title="搜索供应商">
            {webSearchProviderMetadata.map((metadata) => {
              const provider = settings.providers.find((item) => item.provider === metadata.provider);
              if (!provider) return null;
              const requiresApiKey = providerRequiresApiKey(provider.provider);
              const canTest = requiresApiKey && provider.hasApiKey;
              const preview = providerPreview?.provider === provider.provider ? providerPreview : null;
              const editorStatus = preview ? "success" : hasDraftKey ? "untested" : provider.testStatus;
              const switchLabelId = `web-search-${provider.provider}-switch-label`;

              return (
                <Fragment key={provider.provider}>
                  <SettingsEntry
                    name={metadata.label}
                    icon={<SettingsServiceIcon service={provider.provider} />}
                    disabled={!!busyAction}
                    detail={metadata.description}
                    isDefault={settings.defaultProvider === provider.provider}
                    onEdit={() => setEditor(provider.provider)}
                    actions={requiresApiKey ? [
                      {
                        label: "测试调用",
                        icon: SearchCheck,
                        disabled: !canTest,
                        run: () => void testProvider(provider),
                      },
                      {
                        label: "清除密钥",
                        icon: Trash2,
                        disabled: !provider.hasApiKey,
                        destructive: true,
                        run: () => setClearing(provider.provider),
                      },
                    ] : []}
                  >
                    <div className="web-search-switch-row">
                      <span id={switchLabelId}>
                        {requiresApiKey ? (canTest ? testStatusLabel(provider.testStatus) : "未配置") : "无需密钥"}
                      </span>
                      <Switch
                        aria-label={metadata.label + " 启用"}
                        aria-describedby={switchLabelId}
                        checked={provider.enabled}
                        disabled={busyAction !== null || (!provider.enabled && !canEnableProvider(provider))}
                        onCheckedChange={(checked) => void toggleProvider(provider, checked)}
                      />
                    </div>
                  </SettingsEntry>
                  {editor === provider.provider && (
                    <SettingsEditor
                      icon={<SettingsServiceIcon service={provider.provider} size={20} />}
                      title={metadata.label}
                      busy={!!busyAction}
                      onClose={closeEditor}
                      description={requiresApiKey
                        ? "可以先测试输入的密钥。测试会消耗一次搜索额度。"
                        : "无需密钥，可直接启用并设为默认。若 DuckDuckGo 要求浏览器验证，搜索可能失败。"}
                      footer={requiresApiKey && (
                        <div className="dialog-actions web-search-card__actions">
                          <div>
                            <Button
                              className="settings-action settings-action--primary"
                              disabled={busyAction !== null}
                              onClick={() => void saveProvider(provider)}
                            >
                              {busyAction === `update-${provider.provider}` ? (
                                <LoaderCircle className="is-spinning" size={15} />
                              ) : (
                                <Save size={15} aria-hidden="true" />
                              )}
                              保存
                            </Button>
                            <Button
                              className="settings-action settings-action--quiet"
                              disabled={busyAction !== null || (!canTest && !hasDraftKey)}
                              title="会消耗一次供应商搜索额度"
                              onClick={() => void testProvider(provider, true)}
                            >
                              {busyAction === `test-${provider.provider}` ? (
                                <LoaderCircle className="is-spinning" size={15} />
                              ) : (
                                <SearchCheck size={15} aria-hidden="true" />
                              )}
                              测试调用
                            </Button>
                          </div>
                        </div>
                      )}
                    >
                      {requiresApiKey && (
                        <div className="web-search-status-row">
                          <span className={`web-search-status web-search-status--${editorStatus}`}>
                            {testStatusLabel(editorStatus)}
                          </span>
                          {!hasDraftKey && <span>{testedAtLabel(provider.lastTestedAt)}</span>}
                        </div>
                      )}
                      {requiresApiKey && (
                        <div className="web-search-field web-search-key-field">
                          <span>API Key</span>
                          <SecretField
                            label="API Key"
                            saved={provider.hasApiKey ? { type: "search", provider: provider.provider } : undefined}
                            placeholder={"输入 " + metadata.label + " API Key"}
                            ref={keyInput}
                            onChange={(event) => updateDraftKey(event.target.value)}
                          />
                          <small>测试成功并保存后即可启用。</small>
                        </div>
                      )}
                      {preview && (
                        <div className="web-search-preview" role="status">
                          <strong>统一结果预览</strong>
                          <span>{preview.sample.title}</span>
                          <small>{preview.sample.url}</small>
                        </div>
                      )}
                    </SettingsEditor>
                  )}
                </Fragment>
              );
            })}
          </SettingsGroup>
          <SettingsGroup title="正文解析">
            <SettingsEntry
              name="Firecrawl"
              icon={<SettingsServiceIcon service="firecrawl" />}
              disabled={!!busyAction}
              detail={
                settings.firecrawl.hasApiKey
                  ? testStatusLabel(settings.firecrawl.testStatus)
                  : "未配置 · 解析失败时使用搜索摘要"
              }
              onEdit={() => setEditor("firecrawl")}
              actions={[
                {
                  label: "测试调用",
                  icon: SearchCheck,
                  disabled: !settings.firecrawl.hasApiKey,
                  run: () => void testFirecrawl(),
                },
                {
                  label: "清除密钥",
                  icon: Trash2,
                  disabled: !settings.firecrawl.hasApiKey,
                  destructive: true,
                  run: () => setClearing("firecrawl"),
                },
              ]}
            >
              <div className="web-search-switch-row">
                <span id="firecrawl-switch-label">{settings.firecrawl.enabled ? "已启用" : "未启用"}</span>
                <Switch
                  aria-label="Firecrawl 启用"
                  aria-describedby="firecrawl-switch-label"
                  checked={settings.firecrawl.enabled}
                  disabled={
                    busyAction !== null ||
                    (!settings.firecrawl.enabled &&
                      (!settings.firecrawl.hasApiKey || settings.firecrawl.testStatus !== "success"))
                  }
                  onCheckedChange={(checked) => void toggleFirecrawl(checked)}
                />
              </div>
            </SettingsEntry>
          </SettingsGroup>
          {editor === "firecrawl" && (
            <SettingsEditor
              icon={<SettingsServiceIcon service="firecrawl" size={20} />}
              title="Firecrawl 正文解析"
              description="可以先测试输入的密钥和解析超时。未启用或解析失败时继续使用搜索摘要。"
              busy={!!busyAction}
              onClose={closeEditor}
              footer={
                <div className="dialog-actions web-search-card__actions">
                  <div>
                    <Button
                      className="settings-action settings-action--primary"
                      disabled={busyAction !== null}
                      onClick={() => void saveFirecrawl()}
                    >
                      {busyAction === "update-firecrawl" ? (
                        <LoaderCircle className="is-spinning" size={15} />
                      ) : (
                        <Save size={15} aria-hidden="true" />
                      )}
                      保存
                    </Button>
                    <Button
                      className="settings-action settings-action--quiet"
                      disabled={busyAction !== null || (!settings.firecrawl.hasApiKey && !hasDraftKey) || firecrawlRangeState?.scrapeTimeoutInvalid === true}
                      title="会消耗一次 Firecrawl 解析额度"
                      onClick={() => void testFirecrawl(true)}
                    >
                      {busyAction === "test-firecrawl" ? (
                        <LoaderCircle className="is-spinning" size={15} />
                      ) : (
                        <SearchCheck size={15} aria-hidden="true" />
                      )}
                      测试解析
                    </Button>
                  </div>
                </div>
              }
            >
              <div className="web-search-status-row">
                <span className={`web-search-status web-search-status--${firecrawlStatus}`}>
                  {testStatusLabel(firecrawlStatus)}
                </span>
                {!hasDraftKey && <span>{testedAtLabel(settings.firecrawl.lastTestedAt)}</span>}
              </div>
              <div className="web-search-field web-search-key-field">
                <span>API Key</span>
                <SecretField
                  label="API Key"
                  saved={settings.firecrawl.hasApiKey ? { type: "firecrawl" } : undefined}
                  placeholder={"输入 Firecrawl API Key"}
                  ref={keyInput}
                  onChange={(event) => updateDraftKey(event.target.value)}
                />
                <small>仅使用 Firecrawl 官方云端 v2 接口。</small>
              </div>
              <div className="web-search-field-grid web-search-field-grid--firecrawl">
                <label className="web-search-field">
                  <span>解析并发数</span>
                  <input
                    aria-invalid={firecrawlRangeState?.concurrencyInvalid}
                    className="settings-field-control"
                    inputMode="numeric"
                    max={10}
                    min={1}
                    type="number"
                    value={firecrawlDraft.concurrency}
                    onChange={(event) =>
                      setFirecrawlDraft({ ...firecrawlDraft, concurrency: event.target.value })
                    }
                  />
                  <small>范围 1–10，默认 5。</small>
                </label>
                <label className="web-search-field">
                  <span>正文解析超时（ms）</span>
                  <input
                    aria-invalid={firecrawlRangeState?.scrapeTimeoutInvalid}
                    className="settings-field-control"
                    inputMode="numeric"
                    max={60_000}
                    min={1_000}
                    step={1_000}
                    type="number"
                    value={firecrawlDraft.scrapeTimeoutMs}
                    onChange={(event) => {
                      previewVersion.current++;
                      setFirecrawlPreview(null);
                      setFirecrawlDraft({ ...firecrawlDraft, scrapeTimeoutMs: event.target.value });
                    }}
                  />
                  <small>范围 1000–60000，默认 10000ms。</small>
                </label>
                <label className="web-search-field">
                  <span>最大 LLM 来源数</span>
                  <input
                    aria-invalid={firecrawlRangeState?.maxSourcesInvalid}
                    className="settings-field-control"
                    inputMode="numeric"
                    max={20}
                    min={1}
                    type="number"
                    value={firecrawlDraft.maxSourcesForLlm}
                    onChange={(event) =>
                      setFirecrawlDraft({
                        ...firecrawlDraft,
                        maxSourcesForLlm: event.target.value,
                      })
                    }
                  />
                  <small>范围 1–20，实际不超过保留结果数。</small>
                </label>
              </div>
              {firecrawlPreview && (
                <div className="web-search-preview" role="status">
                  <strong>example.com 正文预览</strong>
                  <span>{firecrawlPreview.contentExcerpt}</span>
                </div>
              )}
              <p className="web-search-quota-note">
                <CircleAlert size={15} aria-hidden="true" />
                测试会解析固定的 https://example.com，并消耗一次 Firecrawl 额度。
              </p>
            </SettingsEditor>
          )}
          <ConfirmDialog
            contentClassName="settings-confirm"
            open={clearing !== null}
            title={
              "清除 " +
              (clearing === "firecrawl" ? "Firecrawl" : clearing ? providerLabel(clearing) : "") +
              " 密钥？"
            }
            description="清除后服务将停用，再次使用需要重新配置密钥并测试。"
            confirmLabel="清除"
            pending={!!busyAction}
            onOpenChange={(open) => {
              if (!open) setClearing(null);
            }}
            onConfirm={async () => {
              const provider = settings.providers.find((item) => item.provider === clearing);
              if (provider) await clearProviderKey(provider);
              else if (clearing === "firecrawl") await clearFirecrawlKey();
            }}
          />
        </>
      ) : null}
    </section>
  );
}
