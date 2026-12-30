import { useSettingsOperation } from "../../lib/settings-operation";
import { useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { SettingsServiceIcon } from "./SettingsServiceIcon";
import { toast } from "sonner";
import { Fragment, useRef, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { CircleAlert, LoaderCircle, RefreshCw, Save, SearchCheck } from "lucide-react";

import "element-theme-default/lib/button.css";

import {
  ElementButton as Button,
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
  type TranslationCredentialField,
  type TranslationProviderConfig,
  type TranslationProviderKind,
  type TranslationProviderTestResult,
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

function setNotice({ kind, message }: { kind: "error" | "success"; message: string }) {
  toast[kind](message);
}

type PreferencesDraft = {
  defaultProvider: TranslationProviderKind | typeof noDefaultProviderValue;
  defaultTargetLanguage: string;
  requestTimeoutMs: string;
  autoDetectSource: boolean;
  fallbackEnabled: boolean;
};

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
    return settings.providers.find((item) => item.provider === provider)?.capabilities.targetLanguages ?? [];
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
  const visible = useWorkspaceVisible();
  const settingsQuery = useQuery({
    enabled: visible,
    queryKey: translationSettingsQueryKey,
    queryFn: () => {
      if (!isTauri()) {
        throw new Error("请在工具箱桌面应用中打开翻译配置。");
      }
      return commandData(commands.getTranslationSettings());
    },
  });
  const [editor, setEditor] = useState<TranslationProviderKind | null>(null);
  const fields = useRef<Partial<Record<TranslationCredentialField, HTMLInputElement | null>>>({});
  const [draftReady, setDraftReady] = useState(false);
  const [hasDraft, setHasDraft] = useState(false);
  const [preview, setPreview] = useState<TranslationProviderTestResult | null>(null);
  const draftVersion = useRef(0);
  const testedVersion = useRef<number | null>(null);
  const [localAction, setBusyAction] = useState<string | null>(null);
  const [editingNumber, setEditingNumber] = useState(false);
  const probe = useSettingsOperation("/settings/ai/translation", ["translationTest"], ({ result, error }) => {
    if (testedVersion.current === null) void queryClient.invalidateQueries({ queryKey: translationSettingsQueryKey });
    if (error) { toast.error(error.message); return; }
    if (result?.kind !== "translationTest") return;
    const value = result.value;
    if (testedVersion.current === draftVersion.current) setPreview(value);
    setNotice({
      kind: value.status === "success" ? "success" : "error",
      message: value.status === "success"
        ? `${translationProviderLabel(value.provider)}测试成功，耗时 ${value.latencyMs}ms。`
        : `${translationTestStatusLabel(value.status)}，${value.errorMessage ?? "请检查配置后重试"}`,
    });
  });
  const busyAction = localAction ?? (probe.pending ? "test-" + (probe.entry?.target?.value ?? "") : null);
  useSettingsResidency("/settings/ai/translation",
    localAction ? "pending" : editor || editingNumber ? "dirty" : "clean", editingNumber);
  const settings = settingsQuery.data;
  const preferences = settings && preferencesDraftFrom(settings);
  const eligibleProviders = useMemo(
    () => eligibleTranslationProviders(settings?.providers ?? []),
    [settings?.providers],
  );
  const targetLanguages =
    settings && preferences ? providerLanguages(settings, preferences.defaultProvider) : [];

  const applySettings = (nextSettings: TranslationSettings) => {
    queryClient.setQueryData(translationSettingsQueryKey, nextSettings);
  };

  const runAction = async (action: string, operation: () => Promise<void>) => {
    if (busyAction) return false;
    setBusyAction(action);
    try {
      await operation();
      return true;
    } catch (error) {
      setNotice({ kind: "error", message: errorMessage(error) });
      return false;
    } finally {
      setBusyAction(null);
    }
  };

  const savePreferences = async (next: PreferencesDraft) => {
    const requestTimeoutMs = Number(next.requestTimeoutMs);
    if (!Number.isInteger(requestTimeoutMs) || requestTimeoutMs < 1000 || requestTimeoutMs > 60000) {
      toast.error("请求超时必须是 1000–60000 毫秒之间的整数。");
      return false;
    }
    return runAction("save-preferences", async () => {
      const saved = await commandData(
        commands.updateTranslationPreferences({
          ...next,
          defaultProvider: next.defaultProvider === noDefaultProviderValue ? null : next.defaultProvider,
          requestTimeoutMs,
        }),
      );
      applySettings(saved);
    });
  };

  const credentialChangesFor = (provider: TranslationProviderConfig) =>
    provider.credentialFields.flatMap(({ field }) => {
      const value = fields.current[field]?.value.trim();
      return value ? [{ field, valueChange: { type: "replace" as const, value } }] : [];
    });

  const updateDraft = (provider: TranslationProviderConfig) => {
    draftVersion.current++;
    setPreview(null);
    setHasDraft(provider.credentialFields.some(({ field }) => !!fields.current[field]?.value.trim()));
    setDraftReady(provider.credentialFields.every(({ field, configured }) =>
      configured || !!fields.current[field]?.value.trim()));
  };

  const updateProvider = async (provider: TranslationProviderConfig, enabled: boolean, saveDrafts: boolean) => {
    const credentialChanges = saveDrafts ? credentialChangesFor(provider) : [];
    const nextSettings = await commandData(
      commands.updateTranslationProvider({
        provider: provider.provider,
        enabled,
        credentialChanges,
      }),
    );
    applySettings(nextSettings);
    if (saveDrafts) setEditor(null);
  };

  const saveProvider = async (provider: TranslationProviderConfig) => {
    await runAction(`save-${provider.provider}`, async () => {
      await updateProvider(provider, hasDraft ? false : provider.enabled, true);
      showSaveSuccessToast(`${translationProviderLabel(provider.provider)}配置已保存。`);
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

  const testProvider = async (provider: TranslationProviderConfig, useDraft = false) => {
    if (busyAction) return;
    const credentialChanges = useDraft ? credentialChangesFor(provider) : [];
    testedVersion.current = credentialChanges.length ? draftVersion.current : null;
    setPreview(null);
    await probe.start({ kind: "translationTest", request: { provider: provider.provider, credentialChanges } });
  };

  return (
    <section
      className="ai-settings web-search-settings translation-settings"
      aria-labelledby="translation-heading"
    >
      <header className="ai-settings__header">
        <div>
          <h2 id="translation-heading">翻译配置</h2>
          <p>管理翻译服务，指定默认使用的供应商。</p>
        </div>
      </header>

      {settingsQuery.isLoading ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取翻译配置…
        </div>
      ) : settingsQuery.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          <span>{settingsLoadErrorMessage(settingsQuery.error)}</span>
          <Button
            className="settings-action settings-action--quiet"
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
      ) : settings && preferences ? (
        <>
          <SettingsGroup title="翻译偏好">
            <SettingsRow title="默认翻译服务" description="仅可选择已启用且通过测试的服务。">
              <Select
                disabled={!!busyAction}
                value={preferences.defaultProvider}
                onValueChange={(value) => {
                  const defaultProvider = value as PreferencesDraft["defaultProvider"];
                  const languages = providerLanguages(settings, defaultProvider);
                  void savePreferences({
                    ...preferences,
                    defaultProvider,
                    defaultTargetLanguage: languages.some(
                      (language) => language.code === preferences.defaultTargetLanguage,
                    )
                      ? preferences.defaultTargetLanguage
                      : (languages[0]?.code ?? preferences.defaultTargetLanguage),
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
                      <span className="settings-service-label">
                        <SettingsServiceIcon service={provider.provider} size={16} />
                        {translationProviderLabel(provider.provider)}
                      </span>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </SettingsRow>
            <SettingsRow title="目标语言" description="翻译时优先使用的语言。">
              <Select
                disabled={!!busyAction || !targetLanguages.length}
                value={preferences.defaultTargetLanguage}
                onValueChange={(defaultTargetLanguage) =>
                  void savePreferences({
                    ...preferences,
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
            </SettingsRow>
            <SettingsNumberRow
              onDraftChange={setEditingNumber}
              title="请求超时（毫秒）"
              description="范围为 1,000 到 60,000。"
              value={settings.requestTimeoutMs}
              min={1000}
              max={60000}
              disabled={!!busyAction}
              onCommit={(requestTimeoutMs) => savePreferences({ ...preferences, requestTimeoutMs })}
            />
            <SettingsRow title="原文语言自动检测" description="翻译时自动识别输入语言。">
              <Switch
                aria-label="原文语言自动检测"
                checked={settings.autoDetectSource}
                disabled={!!busyAction}
                onCheckedChange={(autoDetectSource) =>
                  void savePreferences({ ...preferences, autoDetectSource })
                }
              />
            </SettingsRow>
            <SettingsRow title="失败时切换其他已启用供应商" description="当前服务不可用时尝试备用服务。">
              <Switch
                aria-label="失败时切换其他已启用供应商"
                checked={settings.fallbackEnabled}
                disabled={!!busyAction}
                onCheckedChange={(fallbackEnabled) => void savePreferences({ ...preferences, fallbackEnabled })}
              />
            </SettingsRow>
          </SettingsGroup>
          <SettingsGroup title="翻译供应商">
            {settings.providers.map((provider) => {
              const canEnable = provider.configured && provider.testStatus === "success";
              const providerBusy = busyAction?.endsWith(provider.provider) ?? false;
              const status = preview?.status ?? (hasDraft ? "untested" : provider.testStatus);
              const latency = hasDraft ? preview?.latencyMs : provider.lastTestLatencyMs;
              const statusTone = translationStatusTone(status);
              const name = translationProviderLabel(provider.provider);
              return (
                <Fragment key={provider.provider}>
                  <SettingsEntry
                    name={name}
                    icon={<SettingsServiceIcon service={provider.provider} />}
                    disabled={!!busyAction}
                    isDefault={provider.provider === settings.defaultProvider}
                    detail={translationProviderDescription(provider.provider)}
                    onEdit={() => { updateDraft(provider); setEditor(provider.provider); }}
                    actions={[
                      {
                        label: "测试调用",
                        icon: SearchCheck,
                        disabled: !provider.configured,
                        run: () => void testProvider(provider),
                      },
                    ]}
                  >
                    <span className="settings-entry__status">
                      {provider.configured ? translationTestStatusLabel(provider.testStatus) : "未配置"}
                    </span>
                    <Switch
                      aria-label={name + " 启用"}
                      checked={provider.enabled}
                      disabled={busyAction !== null || (!provider.enabled && !canEnable)}
                      onCheckedChange={(enabled) => void toggleProvider(provider, enabled)}
                    />
                  </SettingsEntry>
                  {editor === provider.provider && (
                    <SettingsEditor
                      icon={<SettingsServiceIcon service={provider.provider} size={20} />}
                      title={name}
                      busy={!!busyAction}
                      onClose={() => setEditor(null)}
                      description={
                        translationProviderDescription(provider.provider) +
                        "。测试调用会消耗一次翻译额度。"
                      }
                      footer={
                        <div className="dialog-actions web-search-card__actions">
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
                            className="settings-action settings-action--quiet"
                            disabled={busyAction !== null || !draftReady}
                            title="使用固定无敏感文本执行一次真实翻译"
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
                      }
                    >
                      <div className="web-search-status-row translation-status-row">
                        <span className={`web-search-status web-search-status--${statusTone}`}>
                          {translationTestStatusLabel(status)}
                        </span>
                        {!hasDraft && provider.configurationStatus !== "ready" && (
                          <span>{translationConfigurationStatusLabel(provider.configurationStatus)}</span>
                        )}
                        {latency != null && <span>{latency}ms</span>}
                        {!hasDraft && provider.lastTestedAt && <span>{testedAtLabel(provider.lastTestedAt)}</span>}
                      </div>
                      <div className="translation-credential-grid" onChange={() => updateDraft(provider)}>
                        {provider.credentialFields.map((field) => (
                          <div className="web-search-field web-search-key-field" key={field.field}>
                            <span>{field.label}</span>
                            {field.field === "region" ? (
                              <input
                                aria-label={field.label}
                                autoComplete="off"
                                className="settings-field-control"
                                placeholder={field.configured ? "留空保持不变" : "输入 " + field.label}
                                ref={(node) => { fields.current[field.field] = node; }}
                              />
                            ) : (
                              <SecretField
                                label={field.label}
                                saved={field.configured ? { type: "translation", provider: provider.provider, field: field.field } : undefined}
                                preview={field.maskedValue}
                                placeholder={"输入 " + field.label}
                                ref={(node) => { fields.current[field.field] = node; }}
                              />
                            )}
                          </div>
                        ))}
                      </div>
                      <div className="translation-capabilities">
                        <span>自动检测：{provider.capabilities.supportsAutoDetect ? "支持" : "不支持"}</span>
                        <span>源语言：{provider.capabilities.sourceLanguages.length} 种</span>
                        <span>目标语言：{provider.capabilities.targetLanguages.length} 种</span>
                        <span>单次上限：{provider.capabilities.maxTextLength} 字符</span>
                      </div>
                      {!hasDraft && provider.lastTestError && (
                        <p className="translation-test-error" role="status">
                          <CircleAlert size={14} aria-hidden="true" />
                          {provider.lastTestError}
                        </p>
                      )}
                      {providerBusy && <span className="sr-only">正在更新供应商</span>}
                    </SettingsEditor>
                  )}
                </Fragment>
              );
            })}
          </SettingsGroup>
        </>
      ) : (
        <div className="settings-state settings-state--error" role="alert">
          <CircleAlert size={16} aria-hidden="true" />
          <span>翻译配置返回为空，请重新加载。</span>
          <Button
            className="settings-action settings-action--quiet"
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
