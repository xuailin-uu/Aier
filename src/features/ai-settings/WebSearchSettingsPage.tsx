import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  CircleAlert,
  FileSearch,
  Globe2,
  KeyRound,
  LoaderCircle,
  Save,
  SearchCheck,
  Trash2,
} from "lucide-react";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";

import {
  ElementButton as Button,
  ElementCard as Card,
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
  eligibleDefaultProviders,
  parseBoundedInteger,
  providerLabel,
  webSearchProviderMetadata,
} from "./web-search-form";

const webSearchSettingsQueryKey = ["ai", "web-search-settings"] as const;
const noDefaultProviderValue = "none";

type Notice = {
  kind: "error" | "success";
  message: string;
};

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
  const settingsQuery = useQuery({
    queryKey: webSearchSettingsQueryKey,
    queryFn: () => commandData(commands.getWebSearchSettings()),
  });
  const [generalDraft, setGeneralDraft] = useState<GeneralDraft | null>(null);
  const [firecrawlDraft, setFirecrawlDraft] = useState<FirecrawlDraft | null>(null);
  const [providerKeyDrafts, setProviderKeyDrafts] = useState<
    Partial<Record<WebSearchProviderKind, string>>
  >({});
  const [firecrawlKeyDraft, setFirecrawlKeyDraft] = useState("");
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [providerPreview, setProviderPreview] = useState<WebSearchProviderTestResult | null>(
    null,
  );
  const [firecrawlPreview, setFirecrawlPreview] = useState<FirecrawlTestResult | null>(null);

  useEffect(() => {
    if (!settingsQuery.data) return;
    setGeneralDraft(generalDraftFrom(settingsQuery.data));
    setFirecrawlDraft(firecrawlDraftFrom(settingsQuery.data));
  }, [settingsQuery.data]);

  const settings = settingsQuery.data;
  const eligibleProviders = useMemo(
    () => eligibleDefaultProviders(settings?.providers ?? []),
    [settings?.providers],
  );
  const generalRangeState = generalDraft
    ? {
        resultLimitInvalid:
          parseBoundedInteger(generalDraft.resultLimit, 1, 20) === null,
        searchTimeoutInvalid:
          parseBoundedInteger(generalDraft.searchTimeoutMs, 1_000, 60_000) === null,
      }
    : null;
  const firecrawlRangeState = firecrawlDraft
    ? {
        concurrencyInvalid:
          parseBoundedInteger(firecrawlDraft.concurrency, 1, 10) === null,
        scrapeTimeoutInvalid:
          parseBoundedInteger(firecrawlDraft.scrapeTimeoutMs, 1_000, 60_000) === null,
        maxSourcesInvalid:
          parseBoundedInteger(firecrawlDraft.maxSourcesForLlm, 1, 20) === null,
      }
    : null;

  const applySettings = (nextSettings: WebSearchSettings) => {
    queryClient.setQueryData(webSearchSettingsQueryKey, nextSettings);
  };

  const runAction = async (
    action: string,
    operation: () => Promise<void>,
    refreshAfter = false,
  ) => {
    if (busyAction) return;
    setBusyAction(action);
    setNotice(null);
    try {
      await operation();
    } catch (error) {
      setNotice({ kind: "error", message: errorMessage(error) });
    } finally {
      if (refreshAfter) {
        await queryClient.invalidateQueries({ queryKey: webSearchSettingsQueryKey });
      }
      setBusyAction(null);
    }
  };

  const saveGeneralSettings = async () => {
    if (!settings || !generalDraft) return;
    const resultLimit = parseBoundedInteger(generalDraft.resultLimit, 1, 20);
    const searchTimeoutMs = parseBoundedInteger(
      generalDraft.searchTimeoutMs,
      1_000,
      60_000,
    );
    if (resultLimit === null || searchTimeoutMs === null) {
      setNotice({
        kind: "error",
        message: "请检查保留结果数（1–20）和搜索超时（1000–60000ms）。",
      });
      return;
    }
    await runAction("save-general", async () => {
      const nextSettings = await commandData(
        commands.updateWebSearchPreferences({
          defaultProvider:
            generalDraft.defaultProvider === noDefaultProviderValue
              ? null
              : generalDraft.defaultProvider,
          resultLimit,
          searchTimeoutMs,
        }),
      );
      applySettings(nextSettings);
      showSaveSuccessToast("通用搜索参数已保存。");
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
      setProviderKeyDrafts((drafts) => ({ ...drafts, [provider.provider]: "" }));
      setProviderPreview((preview) =>
        preview?.provider === provider.provider ? null : preview,
      );
      if (saveFeedback) showSaveSuccessToast(successMessage);
      else setNotice({ kind: "success", message: successMessage });
    });
  };

  const saveProvider = async (provider: WebSearchProviderConfig) => {
    const apiKeyChange = apiKeyChangeForDraft(providerKeyDrafts[provider.provider] ?? "");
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
      enabled
        ? `${providerLabel(provider.provider)} 已启用。`
        : `${providerLabel(provider.provider)} 已停用。`,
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

  const testProvider = async (provider: WebSearchProviderConfig) => {
    await runAction(
      `test-${provider.provider}`,
      async () => {
        const result = await commandData(
          commands.testWebSearchProvider({ provider: provider.provider }),
        );
        setProviderPreview(result);
        setNotice({
          kind: "success",
          message: `${providerLabel(provider.provider)} 测试成功，耗时 ${result.latencyMs}ms。`,
        });
      },
      true,
    );
  };

  const parseFirecrawlDraft = () => {
    if (!firecrawlDraft) return null;
    const concurrency = parseBoundedInteger(firecrawlDraft.concurrency, 1, 10);
    const scrapeTimeoutMs = parseBoundedInteger(
      firecrawlDraft.scrapeTimeoutMs,
      1_000,
      60_000,
    );
    const maxSourcesForLlm = parseBoundedInteger(
      firecrawlDraft.maxSourcesForLlm,
      1,
      20,
    );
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
      setFirecrawlKeyDraft("");
      if (apiKeyChange.type !== "unchanged") setFirecrawlPreview(null);
      if (saveFeedback) showSaveSuccessToast(successMessage);
      else setNotice({ kind: "success", message: successMessage });
    });
  };

  const saveFirecrawl = async () => {
    if (!settings) return;
    const values = parseFirecrawlDraft();
    if (!values) return;
    const apiKeyChange = apiKeyChangeForDraft(firecrawlKeyDraft);
    await updateFirecrawl(
      settings.firecrawl.enabled,
      apiKeyChange,
      values,
      "Firecrawl 配置已保存。",
      true,
    );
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

  const testFirecrawl = async () => {
    await runAction(
      "test-firecrawl",
      async () => {
        const result = await commandData(commands.testFirecrawl());
        setFirecrawlPreview(result);
        setNotice({
          kind: "success",
          message: `Firecrawl 测试成功，耗时 ${result.latencyMs}ms。`,
        });
      },
      true,
    );
  };

  return (
    <section className="ai-settings web-search-settings" aria-labelledby="web-search-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="web-search-heading">联网搜索</h2>
          <p>配置单一默认搜索引擎与可选正文解析；不会聚合多个供应商的结果。</p>
        </div>
      </header>

      {notice && (
        <div
          className={`settings-notice web-search-notice web-search-notice--${notice.kind}`}
          role={notice.kind === "error" ? "alert" : "status"}
        >
          {notice.kind === "success" ? (
            <CheckCircle2 size={16} aria-hidden="true" />
          ) : (
            <CircleAlert size={16} aria-hidden="true" />
          )}
          <span>{notice.message}</span>
        </div>
      )}

      {settingsQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />正在读取联网搜索配置…
        </div>
      ) : settingsQuery.isError ? (
        <div className="settings-state settings-state--error">
          {errorMessage(settingsQuery.error)}
        </div>
      ) : settings && generalDraft && firecrawlDraft ? (
        <div className="web-search-settings__content">
          <Card
            className="web-search-card web-search-card--general"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={(
              <div className="web-search-card__heading">
                <span className="web-search-card__icon" aria-hidden="true">
                  <Globe2 size={18} />
                </span>
                <div>
                  <h3>通用搜索</h3>
                  <p>正常搜索只调用默认供应商，参数对三家供应商统一生效。</p>
                </div>
              </div>
            )}
          >
            <div className="web-search-field-grid web-search-field-grid--general">
              <label className="web-search-field">
                <span>默认搜索引擎</span>
                <Select
                  value={generalDraft.defaultProvider}
                  onValueChange={(value) =>
                    setGeneralDraft((draft) =>
                      draft
                        ? {
                            ...draft,
                            defaultProvider: value as GeneralDraft["defaultProvider"],
                          }
                        : draft,
                    )
                  }
                >
                  <SelectTrigger className="web-search-select" aria-label="默认搜索引擎">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value={noDefaultProviderValue}>暂不选择</SelectItem>
                    {eligibleProviders.map((provider) => (
                      <SelectItem key={provider.provider} value={provider.provider}>
                        {providerLabel(provider.provider)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <small>仅显示已配置、测试成功并启用的供应商。</small>
              </label>
              <label className="web-search-field">
                <span>保留结果数</span>
                <input
                  aria-invalid={generalRangeState?.resultLimitInvalid}
                  className="settings-field-control"
                  inputMode="numeric"
                  max={20}
                  min={1}
                  type="number"
                  value={generalDraft.resultLimit}
                  onChange={(event) =>
                    setGeneralDraft({ ...generalDraft, resultLimit: event.target.value })
                  }
                />
                <small>范围 1–20，默认 10。</small>
              </label>
              <label className="web-search-field">
                <span>搜索超时（ms）</span>
                <input
                  aria-invalid={generalRangeState?.searchTimeoutInvalid}
                  className="settings-field-control"
                  inputMode="numeric"
                  max={60_000}
                  min={1_000}
                  step={1_000}
                  type="number"
                  value={generalDraft.searchTimeoutMs}
                  onChange={(event) =>
                    setGeneralDraft({ ...generalDraft, searchTimeoutMs: event.target.value })
                  }
                />
                <small>范围 1000–60000，默认 10000ms。</small>
              </label>
            </div>
            <div className="web-search-card__actions">
              <Button
                className="settings-action settings-action--primary"
                disabled={busyAction !== null}
                onClick={() => void saveGeneralSettings()}
              >
                {busyAction === "save-general" ? (
                  <LoaderCircle className="is-spinning" size={15} />
                ) : (
                  <Save size={15} aria-hidden="true" />
                )}
                保存通用参数
              </Button>
            </div>
          </Card>

          <section className="web-search-provider-section" aria-labelledby="provider-list-heading">
            <div className="web-search-section-heading">
              <div>
                <h3 id="provider-list-heading">搜索供应商</h3>
                <p>固定支持以下三家供应商；测试会消耗对应供应商的免费或付费额度。</p>
              </div>
            </div>
            <div className="web-search-provider-grid">
              {webSearchProviderMetadata.map((metadata) => {
                const provider = settings.providers.find(
                  (item) => item.provider === metadata.provider,
                );
                if (!provider) return null;
                const providerBusy = busyAction?.endsWith(provider.provider) ?? false;
                const canEnable = provider.hasApiKey && provider.testStatus === "success";
                const preview =
                  providerPreview?.provider === provider.provider ? providerPreview : null;
                const switchLabelId = `web-search-${provider.provider}-switch-label`;

                return (
                  <Card
                    className="web-search-card web-search-provider-card"
                    bodyStyle={{ padding: "var(--space-4)" }}
                    key={provider.provider}
                    header={(
                      <div className="web-search-provider-card__header">
                        <div className="web-search-card__heading">
                          <span className="web-search-card__icon" aria-hidden="true">
                            <KeyRound size={18} />
                          </span>
                          <div>
                            <h3>{metadata.label}</h3>
                            <p>{metadata.description}</p>
                          </div>
                        </div>
                        <div className="web-search-switch-row">
                          <span id={switchLabelId}>{provider.enabled ? "已启用" : "未启用"}</span>
                          <Switch
                            aria-labelledby={switchLabelId}
                            checked={provider.enabled}
                            disabled={busyAction !== null || (!provider.enabled && !canEnable)}
                            onCheckedChange={(checked) =>
                              void toggleProvider(provider, checked)
                            }
                          />
                        </div>
                      </div>
                    )}
                  >
                    <div className="web-search-status-row">
                      <span
                        className={`web-search-status web-search-status--${provider.testStatus}`}
                      >
                        {testStatusLabel(provider.testStatus)}
                      </span>
                      <span>{provider.hasApiKey ? "API Key 已保存" : "未配置 API Key"}</span>
                      <span>{testedAtLabel(provider.lastTestedAt)}</span>
                    </div>
                    <label className="web-search-field web-search-key-field">
                      <span>API Key</span>
                      <input
                        autoComplete="off"
                        className="settings-field-control"
                        placeholder={
                          provider.hasApiKey
                            ? "已安全保存；输入新值可替换"
                            : `输入 ${metadata.label} API Key`
                        }
                        type="password"
                        value={providerKeyDrafts[provider.provider] ?? ""}
                        onChange={(event) =>
                          setProviderKeyDrafts((drafts) => ({
                            ...drafts,
                            [provider.provider]: event.target.value,
                          }))
                        }
                      />
                      <small>密钥不会回显，保存后测试成功才能启用。</small>
                    </label>
                    {preview && (
                      <div className="web-search-preview" role="status">
                        <strong>统一结果预览</strong>
                        <span>{preview.sample.title}</span>
                        <small>{preview.sample.url}</small>
                      </div>
                    )}
                    <div className="web-search-card__actions web-search-card__actions--spread">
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
                          className="settings-action settings-action--test"
                          disabled={busyAction !== null || !provider.hasApiKey}
                          title="会消耗一次供应商搜索额度"
                          onClick={() => void testProvider(provider)}
                        >
                          {busyAction === `test-${provider.provider}` ? (
                            <LoaderCircle className="is-spinning" size={15} />
                          ) : (
                            <SearchCheck size={15} aria-hidden="true" />
                          )}
                          测试调用
                        </Button>
                      </div>
                      {provider.hasApiKey && (
                        <Button
                          className="settings-action settings-action--delete"
                          disabled={providerBusy || busyAction !== null}
                          onClick={() => void clearProviderKey(provider)}
                        >
                          <Trash2 size={15} aria-hidden="true" />
                          清除密钥
                        </Button>
                      )}
                    </div>
                  </Card>
                );
              })}
            </div>
          </section>

          <Card
            className="web-search-card web-search-firecrawl-card"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={(
              <div className="web-search-provider-card__header">
                <div className="web-search-card__heading">
                  <span className="web-search-card__icon" aria-hidden="true">
                    <FileSearch size={18} />
                  </span>
                  <div>
                    <h3>Firecrawl 正文解析</h3>
                    <p>可选解析搜索结果正文；未启用或解析失败时继续使用搜索摘要。</p>
                  </div>
                </div>
                <div className="web-search-switch-row">
                  <span id="firecrawl-switch-label">
                    {settings.firecrawl.enabled ? "已启用" : "未启用"}
                  </span>
                  <Switch
                    aria-labelledby="firecrawl-switch-label"
                    checked={settings.firecrawl.enabled}
                    disabled={
                      busyAction !== null ||
                      (!settings.firecrawl.enabled &&
                        (!settings.firecrawl.hasApiKey ||
                          settings.firecrawl.testStatus !== "success"))
                    }
                    onCheckedChange={(checked) => void toggleFirecrawl(checked)}
                  />
                </div>
              </div>
            )}
          >
            <div className="web-search-status-row">
              <span
                className={`web-search-status web-search-status--${settings.firecrawl.testStatus}`}
              >
                {testStatusLabel(settings.firecrawl.testStatus)}
              </span>
              <span>
                {settings.firecrawl.hasApiKey ? "API Key 已保存" : "未配置 API Key"}
              </span>
              <span>{testedAtLabel(settings.firecrawl.lastTestedAt)}</span>
            </div>
            <label className="web-search-field web-search-key-field">
              <span>API Key</span>
              <input
                autoComplete="off"
                className="settings-field-control"
                placeholder={
                  settings.firecrawl.hasApiKey
                    ? "已安全保存；输入新值可替换"
                    : "输入 Firecrawl API Key"
                }
                type="password"
                value={firecrawlKeyDraft}
                onChange={(event) => setFirecrawlKeyDraft(event.target.value)}
              />
              <small>仅使用 Firecrawl 官方云端 v2 接口。</small>
            </label>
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
                  onChange={(event) =>
                    setFirecrawlDraft({
                      ...firecrawlDraft,
                      scrapeTimeoutMs: event.target.value,
                    })
                  }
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
            <div className="web-search-card__actions web-search-card__actions--spread">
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
                  className="settings-action settings-action--test"
                  disabled={busyAction !== null || !settings.firecrawl.hasApiKey}
                  title="会消耗一次 Firecrawl 解析额度"
                  onClick={() => void testFirecrawl()}
                >
                  {busyAction === "test-firecrawl" ? (
                    <LoaderCircle className="is-spinning" size={15} />
                  ) : (
                    <SearchCheck size={15} aria-hidden="true" />
                  )}
                  测试解析
                </Button>
              </div>
              {settings.firecrawl.hasApiKey && (
                <Button
                  className="settings-action settings-action--delete"
                  disabled={busyAction !== null}
                  onClick={() => void clearFirecrawlKey()}
                >
                  <Trash2 size={15} aria-hidden="true" />
                  清除密钥
                </Button>
              )}
            </div>
          </Card>
        </div>
      ) : null}
    </section>
  );
}
