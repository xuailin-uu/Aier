import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import {
  CheckCircle2,
  CircleAlert,
  KeyRound,
  Languages,
  LoaderCircle,
  RefreshCw,
  Save,
  SearchCheck,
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
  Switch,
} from "../../components/ui";
import {
  commands,
  type TranslationCredentialField,
  type TranslationProviderConfig,
  type TranslationProviderKind,
  type TranslationSettings,
} from "../../lib/ipc/bindings";
import { AiCommandError, commandData, errorMessage } from "./ipc";
import {
  eligibleTranslationProviders,
  translationConfigurationStatusLabel,
  translationProviderDescription,
  translationProviderLabel,
  translationStatusTone,
  translationTestStatusLabel,
  translationSettingsQueryKey,
} from "./translation-form";

const noDefaultProviderValue = "none";

type Notice = {
  kind: "error" | "success";
  message: string;
};

type PreferencesDraft = {
  defaultProvider: TranslationProviderKind | typeof noDefaultProviderValue;
  defaultTargetLanguage: string;
  requestTimeoutMs: string;
  autoDetectSource: boolean;
  fallbackEnabled: boolean;
};

type CredentialDrafts = Partial<
  Record<
    TranslationProviderKind,
    Partial<Record<TranslationCredentialField, string>>
  >
>;

function preferencesDraftFrom(settings: TranslationSettings): PreferencesDraft {
  return {
    defaultProvider: settings.defaultProvider ?? noDefaultProviderValue,
    defaultTargetLanguage: settings.defaultTargetLanguage,
    requestTimeoutMs: String(settings.requestTimeoutMs),
    autoDetectSource: settings.autoDetectSource,
    fallbackEnabled: settings.fallbackEnabled,
  };
}

function testedAtLabel(value: string | null): string {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return new Intl.DateTimeFormat("zh-CN", {
    dateStyle: "short",
    timeStyle: "short",
  }).format(date);
}

function providerLanguages(
  settings: TranslationSettings,
  provider: TranslationProviderKind | typeof noDefaultProviderValue,
) {
  if (provider !== noDefaultProviderValue) {
    return (
      settings.providers.find((item) => item.provider === provider)?.capabilities
        .targetLanguages ?? []
    );
  }
  const languages = new Map<string, string>();
  for (const item of settings.providers) {
    for (const language of item.capabilities.targetLanguages) {
      languages.set(language.code, language.label);
    }
  }
  return [...languages].map(([code, label]) => ({ code, label }));
}

function settingsLoadErrorMessage(error: unknown): string {
  const message = errorMessage(error);
  if (
    error instanceof AiCommandError &&
    error.detail.code === "ipc.unexpected_error" &&
    (/get_translation_settings/i.test(message) || /command.+not found/i.test(message))
  ) {
    return `当前运行的后端未加载翻译配置命令，请完全退出旧程序并重新构建、启动 Tauri 应用。原始错误：${message}`;
  }
  return message;
}

export function TranslationSettingsPage() {
  const queryClient = useQueryClient();
  const settingsQuery = useQuery({
    queryKey: translationSettingsQueryKey,
    queryFn: () => {
      if (!isTauri()) {
        throw new Error(
          "当前只启动了前端 Vite 服务，无法读取桌面端翻译配置。请使用 pnpm tauri:dev 启动完整应用。",
        );
      }
      return commandData(commands.getTranslationSettings());
    },
  });
  const [preferencesDraft, setPreferencesDraft] = useState<PreferencesDraft | null>(null);
  const [credentialDrafts, setCredentialDrafts] = useState<CredentialDrafts>({});
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);

  useEffect(() => {
    if (settingsQuery.data) {
      setPreferencesDraft(preferencesDraftFrom(settingsQuery.data));
    }
  }, [settingsQuery.data]);

  const settings = settingsQuery.data;
  // 查询完成和 effect 同步草稿之间会隔一个渲染周期。直接从查询结果派生首帧草稿，
  // 避免成功响应被末尾的空分支吞掉，导致设置内容短暂或持续显示为空白。
  const visiblePreferencesDraft = useMemo(
    () => preferencesDraft ?? (settings ? preferencesDraftFrom(settings) : null),
    [preferencesDraft, settings],
  );
  const eligibleProviders = useMemo(
    () => eligibleTranslationProviders(settings?.providers ?? []),
    [settings?.providers],
  );
  const targetLanguages = useMemo(
    () =>
      settings && visiblePreferencesDraft
        ? providerLanguages(settings, visiblePreferencesDraft.defaultProvider)
        : [],
    [settings, visiblePreferencesDraft],
  );
  const parsedTimeout = Number(visiblePreferencesDraft?.requestTimeoutMs ?? "");
  const timeoutInvalid =
    !Number.isInteger(parsedTimeout) || parsedTimeout < 1_000 || parsedTimeout > 60_000;

  const applySettings = (nextSettings: TranslationSettings) => {
    queryClient.setQueryData(translationSettingsQueryKey, nextSettings);
  };

  const runAction = async (action: string, operation: () => Promise<void>) => {
    if (busyAction) return;
    setBusyAction(action);
    setNotice(null);
    try {
      await operation();
    } catch (error) {
      setNotice({ kind: "error", message: errorMessage(error) });
    } finally {
      setBusyAction(null);
    }
  };

  const savePreferences = async () => {
    if (!visiblePreferencesDraft || timeoutInvalid) {
      setNotice({
        kind: "error",
        message: "请求超时必须是 1000–60000ms 之间的整数。",
      });
      return;
    }
    await runAction("save-preferences", async () => {
      const nextSettings = await commandData(
        commands.updateTranslationPreferences({
          defaultProvider:
            visiblePreferencesDraft.defaultProvider === noDefaultProviderValue
              ? null
              : visiblePreferencesDraft.defaultProvider,
          defaultTargetLanguage: visiblePreferencesDraft.defaultTargetLanguage,
          requestTimeoutMs: parsedTimeout,
          autoDetectSource: visiblePreferencesDraft.autoDetectSource,
          fallbackEnabled: visiblePreferencesDraft.fallbackEnabled,
        }),
      );
      applySettings(nextSettings);
      setNotice({ kind: "success", message: "默认翻译设置已保存。" });
    });
  };

  const updateProvider = async (
    provider: TranslationProviderConfig,
    enabled: boolean,
    saveDrafts: boolean,
  ) => {
    const drafts = credentialDrafts[provider.provider] ?? {};
    const credentialChanges = saveDrafts
      ? provider.credentialFields.flatMap((field) => {
          const value = drafts[field.field]?.trim();
          return value
            ? [{ field: field.field, valueChange: { type: "replace" as const, value } }]
            : [];
        })
      : [];
    const nextSettings = await commandData(
      commands.updateTranslationProvider({
        provider: provider.provider,
        enabled,
        credentialChanges,
      }),
    );
    applySettings(nextSettings);
    if (saveDrafts) {
      setCredentialDrafts((current) => ({ ...current, [provider.provider]: {} }));
    }
  };

  const saveProvider = async (provider: TranslationProviderConfig) => {
    await runAction(`save-${provider.provider}`, async () => {
      const hasReplacement = Object.values(
        credentialDrafts[provider.provider] ?? {},
      ).some((value) => value?.trim());
      await updateProvider(provider, hasReplacement ? false : provider.enabled, true);
      setNotice({
        kind: "success",
        message: hasReplacement
          ? `${translationProviderLabel(provider.provider)}凭证已加密保存，请重新测试后启用。`
          : `${translationProviderLabel(provider.provider)}配置已保存。`,
      });
    });
  };

  const toggleProvider = async (provider: TranslationProviderConfig, enabled: boolean) => {
    await runAction(`toggle-${provider.provider}`, async () => {
      await updateProvider(provider, enabled, false);
      setNotice({
        kind: "success",
        message: `${translationProviderLabel(provider.provider)}已${enabled ? "启用" : "停用"}。`,
      });
    });
  };

  const testProvider = async (provider: TranslationProviderConfig) => {
    await runAction(`test-${provider.provider}`, async () => {
      const result = await commandData(
        commands.testTranslationProvider({ provider: provider.provider }),
      );
      await queryClient.invalidateQueries({ queryKey: translationSettingsQueryKey });
      setNotice({
        kind: result.status === "success" ? "success" : "error",
        message:
          result.status === "success"
            ? `${translationProviderLabel(provider.provider)}测试成功，耗时 ${result.latencyMs}ms。`
            : `${translationTestStatusLabel(result.status)}：${result.errorMessage ?? "请检查配置后重试"}`,
      });
    });
  };

  return (
    <section className="ai-settings web-search-settings translation-settings" aria-labelledby="translation-heading">
      <header className="ai-settings__header">
        <div>
          <h2 id="translation-heading">翻译配置</h2>
          <p>凭证只提交给后端并经 Windows DPAPI 加密保存，界面不会回显完整密钥。</p>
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
          <LoaderCircle className="is-spinning" size={18} />正在读取翻译配置…
        </div>
      ) : settingsQuery.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          <span>{settingsLoadErrorMessage(settingsQuery.error)}</span>
          <Button
            className="settings-action settings-action--test"
            disabled={settingsQuery.isFetching}
            onClick={() => void settingsQuery.refetch()}
          >
            <RefreshCw
              className={settingsQuery.isFetching ? "is-spinning" : undefined}
              size={15}
              aria-hidden="true"
            />
            重新加载
          </Button>
        </div>
      ) : settings && visiblePreferencesDraft ? (
        <div className="web-search-settings__content">
          <Card
            className="web-search-card web-search-card--general"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={(
              <div className="web-search-card__heading">
                <span className="web-search-card__icon" aria-hidden="true">
                  <Languages size={18} />
                </span>
                <div>
                  <h3>默认翻译设置</h3>
                  <p>默认供应商只允许选择已启用、凭证完整且测试成功的项目。</p>
                </div>
              </div>
            )}
          >
            <div className="web-search-field-grid web-search-field-grid--general translation-preferences-grid">
              <label className="web-search-field">
                <span>默认翻译供应商</span>
                <Select
                  value={visiblePreferencesDraft.defaultProvider}
                  onValueChange={(value) => {
                    const defaultProvider = value as PreferencesDraft["defaultProvider"];
                    const languages = providerLanguages(settings, defaultProvider);
                    setPreferencesDraft({
                      ...visiblePreferencesDraft,
                      defaultProvider,
                      defaultTargetLanguage: languages.some(
                        (language) =>
                          language.code === visiblePreferencesDraft.defaultTargetLanguage,
                      )
                        ? visiblePreferencesDraft.defaultTargetLanguage
                        : languages[0]?.code ??
                          visiblePreferencesDraft.defaultTargetLanguage,
                    });
                  }}
                >
                  <SelectTrigger className="web-search-select" aria-label="默认翻译供应商">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value={noDefaultProviderValue}>暂不选择</SelectItem>
                    {eligibleProviders.map((provider) => (
                      <SelectItem key={provider.provider} value={provider.provider}>
                        {translationProviderLabel(provider.provider)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <small>未通过真实调用测试的供应商不会出现在这里。</small>
              </label>
              <label className="web-search-field">
                <span>默认目标语言</span>
                <Select
                  value={visiblePreferencesDraft.defaultTargetLanguage}
                  onValueChange={(defaultTargetLanguage) =>
                    setPreferencesDraft({
                      ...visiblePreferencesDraft,
                      defaultTargetLanguage,
                    })
                  }
                >
                  <SelectTrigger className="web-search-select" aria-label="默认目标语言">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {targetLanguages.map((language) => (
                      <SelectItem key={language.code} value={language.code}>
                        {language.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </label>
              <label className="web-search-field">
                <span>请求超时（ms）</span>
                <input
                  aria-invalid={timeoutInvalid}
                  className="settings-field-control"
                  inputMode="numeric"
                  min={1_000}
                  max={60_000}
                  step={1_000}
                  type="number"
                  value={visiblePreferencesDraft.requestTimeoutMs}
                  onChange={(event) =>
                    setPreferencesDraft({
                      ...visiblePreferencesDraft,
                      requestTimeoutMs: event.target.value,
                    })
                  }
                />
                <small>范围 1000–60000，默认 10000ms。</small>
              </label>
            </div>
            <div className="translation-preference-switches">
              <div className="web-search-switch-row">
                <span id="translation-auto-detect-label">原文语言自动检测</span>
                <Switch
                  aria-labelledby="translation-auto-detect-label"
                  checked={visiblePreferencesDraft.autoDetectSource}
                  onCheckedChange={(autoDetectSource) =>
                    setPreferencesDraft({
                      ...visiblePreferencesDraft,
                      autoDetectSource,
                    })
                  }
                />
              </div>
              <div className="web-search-switch-row">
                <span id="translation-fallback-label">失败时切换其他已启用供应商</span>
                <Switch
                  aria-labelledby="translation-fallback-label"
                  checked={visiblePreferencesDraft.fallbackEnabled}
                  onCheckedChange={(fallbackEnabled) =>
                    setPreferencesDraft({
                      ...visiblePreferencesDraft,
                      fallbackEnabled,
                    })
                  }
                />
              </div>
            </div>
            <div className="web-search-card__actions">
              <Button
                className="settings-action settings-action--primary"
                disabled={busyAction !== null || timeoutInvalid}
                onClick={() => void savePreferences()}
              >
                {busyAction === "save-preferences" ? (
                  <LoaderCircle className="is-spinning" size={15} />
                ) : (
                  <Save size={15} aria-hidden="true" />
                )}
                保存默认设置
              </Button>
            </div>
          </Card>

          <section className="web-search-provider-section" aria-labelledby="translation-provider-heading">
            <div className="web-search-section-heading">
              <div>
                <h3 id="translation-provider-heading">翻译供应商</h3>
                <p>测试使用固定文本 “Hello.” 翻译为简体中文，会消耗一次供应商额度。</p>
              </div>
            </div>
            <div className="web-search-provider-grid">
              {settings.providers.map((provider) => {
                const canEnable = provider.configured && provider.testStatus === "success";
                const providerBusy = busyAction?.endsWith(provider.provider) ?? false;
                const statusTone = translationStatusTone(provider.testStatus);
                const switchLabelId = `translation-${provider.provider}-switch-label`;
                return (
                  <Card
                    className="web-search-card web-search-provider-card translation-provider-card"
                    bodyStyle={{ padding: "var(--space-4)" }}
                    key={provider.provider}
                    header={(
                      <div className="web-search-provider-card__header">
                        <div className="web-search-card__heading">
                          <span className="web-search-card__icon" aria-hidden="true">
                            <KeyRound size={18} />
                          </span>
                          <div>
                            <h3>{translationProviderLabel(provider.provider)}</h3>
                            <p>{translationProviderDescription(provider.provider)}</p>
                          </div>
                        </div>
                        <div className="web-search-switch-row">
                          <span id={switchLabelId}>{provider.enabled ? "已启用" : "未启用"}</span>
                          <Switch
                            aria-labelledby={switchLabelId}
                            checked={provider.enabled}
                            disabled={busyAction !== null || (!provider.enabled && !canEnable)}
                            onCheckedChange={(enabled) => void toggleProvider(provider, enabled)}
                          />
                        </div>
                      </div>
                    )}
                  >
                    <div className="web-search-status-row translation-status-row">
                      <span className={`web-search-status web-search-status--${statusTone}`}>
                        {translationTestStatusLabel(provider.testStatus)}
                      </span>
                      <span>{translationConfigurationStatusLabel(provider.configurationStatus)}</span>
                      {provider.lastTestLatencyMs !== null && (
                        <span>{provider.lastTestLatencyMs}ms</span>
                      )}
                      {provider.lastTestedAt && <span>{testedAtLabel(provider.lastTestedAt)}</span>}
                    </div>
                    <div className="translation-credential-grid">
                      {provider.credentialFields.map((field) => (
                        <label className="web-search-field web-search-key-field" key={field.field}>
                          <span>{field.label}</span>
                          <input
                            autoComplete="off"
                            className="settings-field-control"
                            placeholder={
                              field.configured
                                ? `${field.maskedValue ?? "••••"}；输入新值可替换`
                                : `输入 ${field.label}`
                            }
                            type={field.field === "region" ? "text" : "password"}
                            value={credentialDrafts[provider.provider]?.[field.field] ?? ""}
                            onChange={(event) =>
                              setCredentialDrafts((current) => ({
                                ...current,
                                [provider.provider]: {
                                  ...(current[provider.provider] ?? {}),
                                  [field.field]: event.target.value,
                                },
                              }))
                            }
                          />
                          <small>{field.configured ? "已配置；后端仅返回掩码。" : "尚未配置。"}</small>
                        </label>
                      ))}
                    </div>
                    <div className="translation-capabilities">
                      <span>自动检测：{provider.capabilities.supportsAutoDetect ? "支持" : "不支持"}</span>
                      <span>源语言：{provider.capabilities.sourceLanguages.length} 种</span>
                      <span>目标语言：{provider.capabilities.targetLanguages.length} 种</span>
                      <span>单次上限：{provider.capabilities.maxTextLength} 字符</span>
                    </div>
                    {provider.lastTestError && (
                      <p className="translation-test-error" role="status">
                        <CircleAlert size={14} aria-hidden="true" />
                        {provider.lastTestError}
                      </p>
                    )}
                    <div className="web-search-card__actions">
                      <Button
                        className="settings-action settings-action--primary"
                        disabled={busyAction !== null}
                        onClick={() => void saveProvider(provider)}
                      >
                        {busyAction === `save-${provider.provider}` ? (
                          <LoaderCircle className="is-spinning" size={15} />
                        ) : (
                          <Save size={15} aria-hidden="true" />
                        )}
                        保存
                      </Button>
                      <Button
                        className="settings-action settings-action--test"
                        disabled={busyAction !== null || !provider.configured}
                        title="使用固定无敏感文本执行一次真实翻译"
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
                    {providerBusy && <span className="sr-only">正在更新供应商</span>}
                  </Card>
                );
              })}
            </div>
          </section>
        </div>
      ) : (
        <div className="settings-state settings-state--error" role="alert">
          <CircleAlert size={16} aria-hidden="true" />
          <span>翻译配置返回为空，请重新加载。</span>
          <Button
            className="settings-action settings-action--test"
            disabled={settingsQuery.isFetching}
            onClick={() => void settingsQuery.refetch()}
          >
            <RefreshCw
              className={settingsQuery.isFetching ? "is-spinning" : undefined}
              size={15}
              aria-hidden="true"
            />
            重新加载
          </Button>
        </div>
      )}
    </section>
  );
}
