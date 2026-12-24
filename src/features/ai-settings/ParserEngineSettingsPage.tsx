import { SettingsServiceIcon } from "./SettingsServiceIcon";
import { Channel } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  CircleDashed,
  CircleX,
  Download,
  FileScan,
  FlaskConical,
  LoaderCircle,
  RotateCw,
  Save,
  Server,
  Trash2,
} from "lucide-react";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/radio.css";

import {
  ElementButton as Button,
  SettingsEntry, SettingsEditor, SettingsGroup, SecretField,
  ElementRadio as Radio,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type MarkItDownSampleSuiteResult,
  type MinerUInvocationMode,
  type MinerUSampleProgressEvent,
  type MinerUSampleStage,
  type MinerUSampleTestResult,
  type MinerUTier,
  type ParserEngineSettings,
  type ParserEngineTestResult,
  type ParserEngineTestSnapshot,
  type ParserEngineTestStatus,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  markItDownConfigFrom,
  markItDownDraftFrom,
  minerUApiKeyChange,
  minerUConfigFrom,
  minerUDraftFrom,
  normalizeMinerUApiBaseUrl,
  validateMarkItDownDraft,
  validateMinerUDraft,
  type MarkItDownDraft,
  type MinerUDraft,
  type ParserEngineFieldErrors,
} from "./parser-engine-form";

const parserEngineSettingsQueryKey = ["ai", "parser-engines"] as const;

const minerUModeLabels: Record<MinerUInvocationMode, string> = {
  local: "本地调用",
  api: "API 调用",
};

const minerUTierLabels: Record<MinerUTier, string> = {
  flash: "Flash（极速 · pipeline）",
  basic: "Basic（基础 · pipeline）",
  standard: "Standard（推荐 · vlm）",
  advanced: "Advanced（高质量 · vlm）",
};

const markItDownFormats = [
  "Word .docx",
  "PowerPoint .pptx",
  "普通 PDF .pdf",
  "网页 .html / .htm",
  "文本 .txt / .md",
  "数据 .csv / .json / .xml",
] as const;

type BusyAction =
  | "save-markitdown"
  | "test-markitdown"
  | "install-markitdown"
  | "samples-markitdown"
  | "save-mineru"
  | "test-mineru"
  | "sample-mineru"
  | null;

type TestDisplay = {
  status: ParserEngineTestStatus;
  message: string | null;
  details: string | null;
  testedAt: string | null;
  latencyMs: number | null;
};

export function ParserEngineSettingsPage() {
  const queryClient = useQueryClient();
  const settingsQuery = useQuery({
    queryKey: parserEngineSettingsQueryKey,
    queryFn: () => commandData(commands.getParserEngineSettings()),
  });
  const [markItDownDraft, setMarkItDownDraft] = useState<MarkItDownDraft | null>(null);
  const [minerUDraft, setMinerUDraft] = useState<MinerUDraft | null>(null);
  const [markItDownErrors, setMarkItDownErrors] = useState<ParserEngineFieldErrors>({});
  const [minerUErrors, setMinerUErrors] = useState<ParserEngineFieldErrors>({});
  const [markItDownTest, setMarkItDownTest] = useState<ParserEngineTestResult | null>(null);
  const [minerUTest, setMinerUTest] = useState<ParserEngineTestResult | null>(null);
  const [sampleSuite, setSampleSuite] = useState<MarkItDownSampleSuiteResult | null>(null);
  const [minerUSample, setMinerUSample] = useState<MinerUSampleTestResult | null>(null);
  const [minerUProgress, setMinerUProgress] = useState<MinerUSampleProgressEvent | null>(null);
  const [busyAction, setBusyAction] = useState<BusyAction>(null);
  const [editor, setEditor] = useState<"markItDown" | "minerU" | null>(null);
  const closeEditor = () => {
    setEditor(null);
    setMarkItDownDraft(null);
    setMinerUDraft(null);
    setMarkItDownErrors({});
    setMinerUErrors({});
    setMarkItDownTest(null);
    setMinerUTest(null);
    setSampleSuite(null);
    setMinerUSample(null);
    setMinerUProgress(null);
  };

  useEffect(() => {
    if (!settingsQuery.data || markItDownDraft || minerUDraft) return;
    setMarkItDownDraft(markItDownDraftFrom(settingsQuery.data.markItDown));
    setMinerUDraft(minerUDraftFrom(settingsQuery.data.minerU));
  }, [markItDownDraft, minerUDraft, settingsQuery.data]);

  const updateSettings = (updater: (current: ParserEngineSettings) => ParserEngineSettings) => {
    queryClient.setQueryData<ParserEngineSettings>(parserEngineSettingsQueryKey, (current) =>
      current ? updater(current) : current,
    );
  };

  const saveMarkItDown = async () => {
    if (!markItDownDraft || busyAction) return;
    const errors = validateMarkItDownDraft(markItDownDraft);
    if (Object.keys(errors).length) {
      setMarkItDownErrors(errors);
      toast.error("请先修正 MarkItDown 配置。");
      return;
    }
    setBusyAction("save-markitdown");
    try {
      const saved = await commandData(
        commands.saveMarkitdownConfig({ config: markItDownConfigFrom(markItDownDraft) }),
      );
      setMarkItDownDraft(markItDownDraftFrom(saved));
      setMarkItDownTest(null);
      updateSettings((current) => ({ ...current, markItDown: saved }));
      setEditor(null);
      showSaveSuccessToast("MarkItDown 配置已保存。");
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const testMarkItDown = async (install = false) => {
    if (!markItDownDraft || busyAction) return;
    const errors = validateMarkItDownDraft(markItDownDraft);
    if (Object.keys(errors).length) {
      setMarkItDownErrors(errors);
      toast.error("请先修正 MarkItDown 配置。");
      return;
    }
    setBusyAction(install ? "install-markitdown" : "test-markitdown");
    try {
      const config = markItDownConfigFrom(markItDownDraft);
      const result = await commandData(install
        ? commands.installAndTestMarkitdown({ config })
        : commands.testMarkitdown({ config }));
      setMarkItDownTest(result);
      toast[result.status === "healthy" ? "success" : "error"]("MarkItDown " + testLabel(result.status));
      await settingsQuery.refetch();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const runMarkItDownSamples = async () => {
    if (!markItDownDraft || busyAction) return;
    const errors = validateMarkItDownDraft(markItDownDraft);
    if (Object.keys(errors).length) {
      setMarkItDownErrors(errors);
      toast.error("请先修正 MarkItDown 配置。");
      return;
    }
    setBusyAction("samples-markitdown");
    setSampleSuite(null);
    try {
      const result = await commandData(
        commands.runMarkitdownSampleSuite({ config: markItDownConfigFrom(markItDownDraft) }),
      );
      setSampleSuite(result);
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const saveMinerU = async () => {
    if (!minerUDraft || busyAction) return;
    const errors = validateMinerUDraft(minerUDraft);
    if (Object.keys(errors).length) {
      setMinerUErrors(errors);
      toast.error("请先修正 MinerU 配置。");
      return;
    }
    setBusyAction("save-mineru");
    try {
      const saved = await commandData(
        commands.saveMineruConfig({
          config: minerUConfigFrom(minerUDraft),
          apiKeyChange: minerUApiKeyChange(minerUDraft),
        }),
      );
      setMinerUDraft(minerUDraftFrom(saved));
      setMinerUTest(null);
      updateSettings((current) => ({ ...current, minerU: saved }));
      setEditor(null);
      showSaveSuccessToast("MinerU 配置已保存。");
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const testMinerU = async () => {
    if (!minerUDraft || busyAction) return;
    const errors = validateMinerUDraft(minerUDraft);
    if (Object.keys(errors).length) {
      setMinerUErrors(errors);
      toast.error("请先修正 MinerU 配置。");
      return;
    }
    setBusyAction("test-mineru");
    try {
      const result = await commandData(
        commands.testMineruConnection({
          config: minerUConfigFrom(minerUDraft),
          apiKeyChange: minerUApiKeyChange(minerUDraft),
        }),
      );
      setMinerUTest(result);
      toast[result.status === "healthy" ? "success" : "error"]("MinerU " + testLabel(result.status));
      await settingsQuery.refetch();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const runMinerUSample = async (preferCache = true) => {
    if (!minerUDraft || busyAction) return;
    const errors = validateMinerUDraft(minerUDraft);
    if (Object.keys(errors).length) {
      setMinerUErrors(errors);
      toast.error("请先修正 MinerU 配置。");
      return;
    }
    setBusyAction("sample-mineru");
    setMinerUSample(null);
    setMinerUProgress({
      stage: "preparing",
      percent: 2,
      message: "准备测试文件",
      loadedBytes: null,
      totalBytes: null,
      extractedPages: null,
      totalPages: null,
      reusedCache: false,
    });
    const onProgress = new Channel<MinerUSampleProgressEvent>();
    onProgress.onmessage = (event) => {
      setMinerUProgress(event);
    };
    try {
      const result = await commandData(
        commands.testMineruSample(
          {
            config: minerUConfigFrom(minerUDraft),
            apiKeyChange: minerUApiKeyChange(minerUDraft),
            preferCache,
          },
          onProgress,
        ),
      );
      setMinerUSample(result);
      setMinerUTest(null);
      toast[result.status === "healthy" ? "success" : "error"](
        result.status === "healthy"
          ? result.reusedCache
            ? "MinerU 已复用本地缓存测试文件"
            : "MinerU 简单文件测试通过"
          : "MinerU 简单文件测试失败",
      );
      await settingsQuery.refetch();
    } catch (error) {
      setMinerUProgress((current) => ({
        stage: "failed",
        percent: current?.percent ?? 0,
        message: errorMessage(error),
        loadedBytes: null,
        totalBytes: null,
        extractedPages: null,
        totalPages: null,
        reusedCache: false,
      }));
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const isBusy = busyAction !== null;
  const markItDownDisplay = resultDisplay(
    markItDownTest,
    settingsQuery.data?.markItDown.test,
  );
  const minerUDisplay = resultDisplay(minerUTest, settingsQuery.data?.minerU.test);
  const trimmedMinerUUrl = minerUDraft?.apiBaseUrl.trim() ?? "";
  const normalizedMinerUUrl = minerUDraft ? normalizeMinerUApiBaseUrl(trimmedMinerUUrl) : null;

  return (
    <section className="ai-settings parser-engine-settings" aria-labelledby="parser-engine-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="parser-engine-heading">解析引擎</h2>
          <p>配置知识库导入文档时使用的通用解析与复杂版面解析能力。</p>
        </div>
      </header>

      {settingsQuery.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          <span>{errorMessage(settingsQuery.error)}</span>
          <Button
            className="settings-action settings-action--quiet"
            disabled={settingsQuery.isFetching}
            onClick={() => void settingsQuery.refetch()}
          >
            重新加载
          </Button>
        </div>
      ) : settingsQuery.isLoading || !markItDownDraft || !minerUDraft ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取解析引擎配置…
        </div>
      ) : (
        <SettingsGroup title="文档解析">
          <SettingsEntry
            name="MarkItDown"
            icon={<SettingsServiceIcon service="markItDown" />}
            detail={
              "通用文档 · " + markItDownDraft.executablePath + " · " + testLabel(markItDownDisplay.status)
            }
            onEdit={() => setEditor("markItDown")}
            disabled={isBusy}
            actions={[
              {
                label: "测试引擎",
                icon: FileScan,
                run: () => {
                  setEditor("markItDown");
                  void testMarkItDown();
                },
              },
              {
                label: "样例测试",
                icon: FlaskConical,
                run: () => {
                  setEditor("markItDown");
                  void runMarkItDownSamples();
                },
              },
            ]}
          />
          <SettingsEntry
            name="MinerU"
            icon={<SettingsServiceIcon service="minerU" />}
            detail={
              "图片、扫描件与复杂 PDF · " +
              minerUModeLabels[minerUDraft.mode] +
              " · " +
              testLabel(minerUDisplay.status)
            }
            onEdit={() => setEditor("minerU")}
            disabled={isBusy}
            actions={[
              {
                label: "测试引擎",
                icon: Server,
                run: () => {
                  setEditor("minerU");
                  void testMinerU();
                },
              },
              {
                label: "简单文件测试",
                icon: FlaskConical,
                run: () => {
                  setEditor("minerU");
                  void runMinerUSample();
                },
              },
            ]}
          />
          {editor === "markItDown" && (
            <SettingsEditor
              icon={<SettingsServiceIcon service="markItDown" size={20} />}
              title="MarkItDown"
              busy={isBusy}
              onClose={closeEditor}
              description="使用本地命令将常规文档转为 Markdown。"
              footer={
                <div className="dialog-actions parser-engine-actions">
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={() => void runMarkItDownSamples()}
                  >
                    {busyAction === "samples-markitdown" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <FlaskConical size={15} aria-hidden="true" />
                    )}
                    生成并解析测试文件
                  </Button>
                  <span className="parser-engine-actions__spacer" />
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={() => void testMarkItDown(true)}
                    title="使用 uv 安装到工具箱目录并检查现有配置"
                  >
                    {busyAction === "install-markitdown" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <Download size={15} aria-hidden="true" />
                    )}
                    {busyAction === "install-markitdown" ? "正在安装并检查" : "安装并检查"}
                  </Button>
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={() => void testMarkItDown()}
                  >
                    {busyAction === "test-markitdown" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <FileScan size={15} aria-hidden="true" />
                    )}
                    测试解析
                  </Button>
                  <Button
                    className="settings-action settings-action--primary"
                    disabled={isBusy}
                    onClick={() => void saveMarkItDown()}
                  >
                    {busyAction === "save-markitdown" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <Save size={15} aria-hidden="true" />
                    )}
                    保存
                  </Button>
                </div>
              }
            >
              <div className="parser-engine-format-list" aria-label="MarkItDown 支持格式">
                {markItDownFormats.map((format) => (
                  <span key={format}>{format}</span>
                ))}
              </div>
              <div className="parser-engine-field-grid">
                <Field
                  label="可执行文件"
                  required
                  error={markItDownErrors.executablePath}
                  htmlFor="markitdown-executable"
                >
                  <input
                    aria-describedby={
                      markItDownErrors.executablePath ? "markitdown-executable-error" : undefined
                    }
                    aria-invalid={Boolean(markItDownErrors.executablePath)}
                    className="settings-field-control"
                    id="markitdown-executable"
                    placeholder="markitdown 或完整路径"
                    spellCheck={false}
                    value={markItDownDraft.executablePath}
                    onChange={(event) => {
                      setMarkItDownDraft((current) =>
                        current ? { ...current, executablePath: event.target.value } : current,
                      );
                      setMarkItDownErrors((current) => ({ ...current, executablePath: "" }));
                      setMarkItDownTest(null);
                      setSampleSuite(null);
                    }}
                  />
                  <small>
                    命令名会优先使用工具箱内安装的 MarkItDown，也可以填写可执行文件的完整路径。
                  </small>
                </Field>
                <Field
                  label="单文件超时"
                  required
                  error={markItDownErrors.timeoutSeconds}
                  htmlFor="markitdown-timeout"
                >
                  <div className="parser-engine-input-suffix">
                    <input
                      aria-describedby={
                        markItDownErrors.timeoutSeconds ? "markitdown-timeout-error" : undefined
                      }
                      aria-invalid={Boolean(markItDownErrors.timeoutSeconds)}
                      className="settings-field-control"
                      id="markitdown-timeout"
                      inputMode="numeric"
                      min={5}
                      max={120}
                      type="number"
                      value={markItDownDraft.timeoutSeconds}
                      onChange={(event) => {
                        setMarkItDownDraft((current) =>
                          current ? { ...current, timeoutSeconds: event.target.value } : current,
                        );
                        setMarkItDownErrors((current) => ({ ...current, timeoutSeconds: "" }));
                        setMarkItDownTest(null);
                      }}
                    />
                    <span>秒</span>
                  </div>
                </Field>
              </div>
              <EngineTestPanel display={markItDownDisplay} />
              {sampleSuite && <SampleSuitePanel suite={sampleSuite} />}
            </SettingsEditor>
          )}
          {editor === "minerU" && (
            <SettingsEditor
              icon={<SettingsServiceIcon service="minerU" size={20} />}
              title="MinerU"
              busy={isBusy}
              onClose={closeEditor}
              description="适用于 OCR、多栏排版、公式与复杂表格。支持本机 CLI、MinerU v4 云端或自托管 /v1 API。"
              footer={
                <div className="dialog-actions parser-engine-actions">
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={() => void runMinerUSample(true)}
                  >
                    {busyAction === "sample-mineru" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <FlaskConical size={15} aria-hidden="true" />
                    )}
                    {busyAction === "sample-mineru" ? "正在测试…" : "简单文件测试"}
                  </Button>
                  {minerUSample && (
                    <Button
                      className="settings-action settings-action--quiet"
                      disabled={isBusy}
                      onClick={() => void runMinerUSample(false)}
                      title="忽略本地缓存，重新上传并解析"
                    >
                      <RotateCw size={15} aria-hidden="true" />
                      重新测试
                    </Button>
                  )}
                  <span className="parser-engine-actions__spacer" />
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={() => void testMinerU()}
                  >
                    {busyAction === "test-mineru" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <FileScan size={15} aria-hidden="true" />
                    )}
                    {minerUDraft.mode === "api" ? "测试连接" : "测试本地命令"}
                  </Button>
                  <Button
                    className="settings-action settings-action--primary"
                    disabled={isBusy}
                    onClick={() => void saveMinerU()}
                  >
                    {busyAction === "save-mineru" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <Save size={15} aria-hidden="true" />
                    )}
                    保存
                  </Button>
                </div>
              }
            >
              <div className="parser-engine-mode-group" role="radiogroup" aria-label="MinerU 调用方式">
                {(Object.keys(minerUModeLabels) as MinerUInvocationMode[]).map((mode) => (
                  <Radio
                    checked={minerUDraft.mode === mode}
                    className={
                      minerUDraft.mode === mode
                        ? "parser-engine-mode-option is-active"
                        : "parser-engine-mode-option"
                    }
                    disabled={isBusy}
                    key={mode}
                    value={mode}
                    onChange={() => {
                      setMinerUDraft((current) => (current ? { ...current, mode } : current));
                      setMinerUErrors({});
                      setMinerUTest(null);
                      setMinerUSample(null);
                      setMinerUProgress(null);
                    }}
                  >
                    <strong>{minerUModeLabels[mode]}</strong>
                    <span>
                      {mode === "local"
                        ? "调用本机 mineru 命令"
                        : "连接根地址或 v4 接口"}
                    </span>
                  </Radio>
                ))}
              </div>

              <div className="parser-engine-field-grid">
                {minerUDraft.mode === "local" ? (
                  <Field
                    label="可执行文件"
                    required
                    error={minerUErrors.executablePath}
                    htmlFor="mineru-executable"
                  >
                    <input
                      aria-describedby={minerUErrors.executablePath ? "mineru-executable-error" : undefined}
                      aria-invalid={Boolean(minerUErrors.executablePath)}
                      className="settings-field-control"
                      id="mineru-executable"
                      placeholder="mineru、mineru-kit 或完整路径"
                      spellCheck={false}
                      value={minerUDraft.executablePath}
                      onChange={(event) => {
                        setMinerUDraft((current) =>
                          current ? { ...current, executablePath: event.target.value } : current,
                        );
                        setMinerUErrors((current) => ({ ...current, executablePath: "" }));
                        setMinerUTest(null);
                        setMinerUSample(null);
                      }}
                    />
                    <small className="parser-engine-single-line" title="支持 mineru 与 mineru-kit">
                      支持 mineru / mineru-kit
                    </small>
                  </Field>
                ) : (
                  <>
                    <Field
                      label="API 服务地址"
                      required
                      error={minerUErrors.apiBaseUrl}
                      htmlFor="mineru-api-url"
                    >
                      <input
                        aria-describedby={minerUErrors.apiBaseUrl ? "mineru-api-url-error" : undefined}
                        aria-invalid={Boolean(minerUErrors.apiBaseUrl)}
                        className="settings-field-control"
                        id="mineru-api-url"
                        placeholder="https://mineru.net"
                        spellCheck={false}
                        type="url"
                        value={minerUDraft.apiBaseUrl}
                        onChange={(event) => {
                          setMinerUDraft((current) =>
                            current ? { ...current, apiBaseUrl: event.target.value } : current,
                          );
                          setMinerUErrors((current) => ({ ...current, apiBaseUrl: "" }));
                          setMinerUTest(null);
                          setMinerUSample(null);
                        }}
                      />
                      <small
                        className="parser-engine-single-line"
                        title="支持填写服务根地址（如 https://mineru.net）或 v4 接口地址（如 https://mineru.net/api/v4/extract/task），保存时会自动归一化。"
                      >
                        支持根地址或 v4 接口，自动归一化
                      </small>
                      {normalizedMinerUUrl && normalizedMinerUUrl !== trimmedMinerUUrl && (
                        <small className="parser-engine-single-line" title={normalizedMinerUUrl}>
                          归一化：<code>{normalizedMinerUUrl}</code>
                        </small>
                      )}
                    </Field>
                    <Field label="API Key" error={minerUErrors.apiKey} htmlFor="mineru-api-key">
                      <SecretField
                        label="API Key"
                        saved={minerUDraft.hasSavedApiKey && !minerUDraft.apiKeyDirty ? { type: "mineru" } : undefined}
                        aria-describedby={minerUErrors.apiKey ? "mineru-api-key-error" : undefined}
                        aria-invalid={Boolean(minerUErrors.apiKey)}
                        autoComplete="new-password"
                        className="settings-field-control"
                        id="mineru-api-key"
                        placeholder="MinerU v4 API 必填；本地匿名 /v1 可留空"
                        value={minerUDraft.apiKey}
                        onChange={(event) => {
                          setMinerUDraft((current) =>
                            current ? { ...current, apiKey: event.target.value, apiKeyDirty: true } : current,
                          );
                          setMinerUErrors((current) => ({ ...current, apiKey: "" }));
                          setMinerUTest(null);
                          setMinerUSample(null);
                        }}
                      />
                      {minerUDraft.hasSavedApiKey && minerUDraft.apiKeyDirty && !minerUDraft.apiKey && (
                        <small>保存后将清除已保护的 API Key。</small>
                      )}
                      {minerUDraft.hasSavedApiKey && !minerUDraft.apiKeyDirty && (
                        <Button
                          className="settings-action settings-action--delete parser-engine-clear-secret"
                          disabled={isBusy}
                          size="small"
                          onClick={() => {
                            setMinerUDraft((current) =>
                              current ? { ...current, apiKey: "", apiKeyDirty: true } : current,
                            );
                            setMinerUTest(null);
                            setMinerUSample(null);
                          }}
                        >
                          <Trash2 size={14} aria-hidden="true" />
                          清除已保存 Key
                        </Button>
                      )}
                    </Field>
                  </>
                )}
                <Field label="解析质量" htmlFor="mineru-tier">
                  <Select
                    value={minerUDraft.tier}
                    onValueChange={(value) => {
                      setMinerUDraft((current) =>
                        current ? { ...current, tier: value as MinerUTier } : current,
                      );
                      setMinerUTest(null);
                      setMinerUSample(null);
                    }}
                  >
                    <SelectTrigger id="mineru-tier" aria-label="MinerU 解析质量">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {(Object.keys(minerUTierLabels) as MinerUTier[]).map((tier) => (
                        <SelectItem value={tier} key={tier}>
                          {minerUTierLabels[tier]}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  <small
                    className="parser-engine-single-line"
                    title="Flash / Basic 使用 pipeline，Standard / Advanced 使用 vlm"
                  >
                    Flash/Basic→pipeline；其余→vlm
                  </small>
                </Field>
                <Field label="测试/连接超时" required error={minerUErrors.timeoutSeconds} htmlFor="mineru-timeout">
                  <div className="parser-engine-input-suffix">
                    <input
                      aria-describedby={minerUErrors.timeoutSeconds ? "mineru-timeout-error" : undefined}
                      aria-invalid={Boolean(minerUErrors.timeoutSeconds)}
                      className="settings-field-control"
                      id="mineru-timeout"
                      inputMode="numeric"
                      min={5}
                      max={120}
                      type="number"
                      value={minerUDraft.timeoutSeconds}
                      onChange={(event) => {
                        setMinerUDraft((current) =>
                          current ? { ...current, timeoutSeconds: event.target.value } : current,
                        );
                        setMinerUErrors((current) => ({ ...current, timeoutSeconds: "" }));
                        setMinerUTest(null);
                        setMinerUSample(null);
                      }}
                    />
                    <span>秒</span>
                  </div>
                  <small
                    className="parser-engine-single-line"
                    title="简单文件测试会上传 1 页 PDF 并轮询结果，建议设为 30–120 秒"
                  >
                    文件测试建议 30–120 秒
                  </small>
                </Field>
              </div>
              {minerUProgress && <MinerUProgressPanel progress={minerUProgress} />}
              <EngineTestPanel display={minerUDisplay} />
              {minerUSample && <MinerUSamplePanel result={minerUSample} />}
            </SettingsEditor>
          )}
        </SettingsGroup>
      )}
    </section>
  );
}

function testLabel(status: ParserEngineTestStatus) {
  return status === "healthy" ? "测试通过" : status === "failed" ? "测试失败" : "尚未测试";
}

function Field({
  children,
  error,
  htmlFor,
  label,
  required = false,
}: {
  children: ReactNode;
  error?: string | undefined;
  htmlFor: string;
  label: string;
  required?: boolean;
}) {
  return (
    <div className="field-label parser-engine-field">
      <label className="field-label__text" htmlFor={htmlFor}>
        {label}{required && <span className="field-required" aria-hidden="true">*</span>}
      </label>
      {children}
      {error && <small className="parser-engine-field__error" id={`${htmlFor}-error`} role="alert">{error}</small>}
    </div>
  );
}

function EngineTestPanel({ display }: { display: TestDisplay }) {
  const Icon = display.status === "healthy"
    ? CheckCircle2
    : display.status === "failed"
      ? CircleX
      : CircleDashed;
  const title = display.status === "healthy"
    ? "测试通过"
    : display.status === "failed"
      ? "测试失败"
      : "尚未测试";
  return (
    <div className={`parser-engine-test-result is-${display.status}`} role="status">
      <Icon size={17} aria-hidden="true" />
      <div>
        <strong>{title}</strong>
        {display.message && <p>{display.message}</p>}
        {display.details && <small>{display.details}</small>}
        {display.testedAt && (
          <small>{formatTestTime(display.testedAt)}{display.latencyMs !== null ? ` · ${display.latencyMs} ms` : ""}</small>
        )}
      </div>
    </div>
  );
}

function MinerUProgressPanel({ progress }: { progress: MinerUSampleProgressEvent }) {
  const stageOrder: MinerUSampleStage[] = [
    "uploading",
    "parsing",
    "downloading",
  ];
  const stageIndex = (stage: MinerUSampleStage) => {
    switch (stage) {
      case "preparing":
      case "requestingUpload":
        return -1;
      case "uploading":
        return 0;
      case "parsing":
        return 1;
      case "downloading":
        return 2;
      case "extracting":
      case "done":
        return 3;
      case "failed":
        return -2;
    }
  };
  const current = stageIndex(progress.stage);
  const metricParts: string[] = [`${progress.percent}%`];
  if (progress.loadedBytes !== null && progress.totalBytes !== null) {
    metricParts.push(`${formatBytes(progress.loadedBytes)} / ${formatBytes(progress.totalBytes)}`);
  } else if (progress.loadedBytes !== null) {
    metricParts.push(formatBytes(progress.loadedBytes));
  }
  if (progress.extractedPages !== null && progress.totalPages !== null) {
    metricParts.push(`${progress.extractedPages}/${progress.totalPages} 页`);
  }
  if (progress.reusedCache) {
    metricParts.push("缓存");
  }
  const statusClass = progress.stage === "done"
    ? "is-done"
    : progress.stage === "failed"
      ? "is-failed"
      : "";
  const labels: Record<MinerUSampleStage, string> = {
    preparing: "准备",
    requestingUpload: "申请上传",
    uploading: "上传",
    parsing: "解析",
    downloading: "下载",
    extracting: "解压",
    done: "完成",
    failed: "失败",
  };
  return (
    <div className={`parser-engine-progress ${statusClass}`} role="status" aria-live="polite">
      <div className="parser-engine-progress__header">
        <strong>{progress.message}</strong>
        <span>{metricParts.join(" · ")}</span>
      </div>
      <div
        className="parser-engine-progress__track"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={progress.percent}
        aria-label={progress.message}
      >
        <div
          className="parser-engine-progress__bar"
          style={{ width: `${Math.min(100, Math.max(0, progress.percent))}%` }}
        />
      </div>
      <div className="parser-engine-progress__steps">
        {stageOrder.map((stage, index) => (
          <span
            key={stage}
            className={
              current === index
                ? "is-active"
                : current > index
                  ? "is-complete"
                  : undefined
            }
          >
            {labels[stage]}
          </span>
        ))}
      </div>
    </div>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function MinerUSamplePanel({ result }: { result: MinerUSampleTestResult }) {
  const success = result.status === "healthy";
  return (
    <div className="parser-engine-sample-suite">
      <div className="parser-engine-sample-suite__heading">
        <div>
          <h4>简单文件测试结果</h4>
          <p>{result.message}{result.details ? ` · ${result.details}` : ""}</p>
        </div>
        {result.batchId && <code title={result.batchId}>batch: {result.batchId}</code>}
      </div>
      {(result.savedInputPath || result.savedOutputPath) && (
        <div className="parser-engine-saved-paths">
          {result.savedInputPath && (
            <code title={result.savedInputPath}>测试文件：{result.savedInputPath}</code>
          )}
          {result.savedOutputPath && (
            <code title={result.savedOutputPath}>
              结果缓存{result.reusedCache ? "（已复用）" : ""}：{result.savedOutputPath}
            </code>
          )}
        </div>
      )}
      <div className="parser-engine-sample-table">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>文件</TableHead>
              <TableHead>模型</TableHead>
              <TableHead>状态</TableHead>
              <TableHead>耗时</TableHead>
              <TableHead>预览</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow>
              <TableCell><code>{result.fileName}</code></TableCell>
              <TableCell>{result.modelVersion ?? "local"}</TableCell>
              <TableCell>
                <span className={success ? "parser-engine-sample-status is-success" : "parser-engine-sample-status is-failed"}>
                  {success ? <CheckCircle2 size={14} aria-hidden="true" /> : <CircleX size={14} aria-hidden="true" />}
                  {result.taskState ?? (success ? "done" : "failed")}
                </span>
              </TableCell>
              <TableCell>{result.latencyMs} ms</TableCell>
              <TableCell>
                {result.preview ? (
                  <details className="parser-engine-sample-preview" open>
                    <summary>查看</summary>
                    <pre>{result.preview}</pre>
                  </details>
                ) : "—"}
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
    </div>
  );
}

function SampleSuitePanel({ suite }: { suite: MarkItDownSampleSuiteResult }) {
  return (
    <div className="parser-engine-sample-suite">
      <div className="parser-engine-sample-suite__heading">
        <div>
          <h4>测试文件解析结果</h4>
          <p>{suite.succeeded} 个成功，{suite.failed} 个失败</p>
        </div>
        <code title={suite.outputDirectory}>{suite.outputDirectory}</code>
      </div>
      <div className="parser-engine-sample-table">
        <Table>
          <TableHeader>
            <TableRow><TableHead>格式</TableHead><TableHead>文件</TableHead><TableHead>结果</TableHead><TableHead>耗时</TableHead><TableHead>预览</TableHead></TableRow>
          </TableHeader>
          <TableBody>
            {suite.results.map((result) => (
              <TableRow key={result.fileName}>
                <TableCell>{result.format}</TableCell>
                <TableCell><code>{result.fileName}</code></TableCell>
                <TableCell>
                  <span className={result.success ? "parser-engine-sample-status is-success" : "parser-engine-sample-status is-failed"}>
                    {result.success ? <CheckCircle2 size={14} aria-hidden="true" /> : <CircleX size={14} aria-hidden="true" />}
                    {result.message}
                  </span>
                </TableCell>
                <TableCell>{result.latencyMs} ms</TableCell>
                <TableCell>
                  {result.preview ? (
                    <details className="parser-engine-sample-preview">
                      <summary>查看</summary><pre>{result.preview}</pre>
                    </details>
                  ) : "—"}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </div>
  );
}

function resultDisplay(
  result: ParserEngineTestResult | null,
  snapshot?: ParserEngineTestSnapshot,
): TestDisplay {
  if (result) {
    return {
      status: result.status,
      message: result.message,
      details: result.details,
      testedAt: result.testedAt,
      latencyMs: result.latencyMs,
    };
  }
  return {
    status: snapshot?.status ?? "untested",
    message: snapshot?.lastResultMessage ?? null,
    details: snapshot?.lastResultDetails ?? null,
    testedAt: snapshot?.lastTestedAt ?? null,
    latencyMs: snapshot?.lastLatencyMs ?? null,
  };
}

function formatTestTime(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString("zh-CN", { hour12: false });
}
