import { useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { SettingsServiceIcon } from "./SettingsServiceIcon";
import { useSettingsOperation } from "../../lib/settings-operation";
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
  Save,
  Server,
  Trash2,
} from "lucide-react";

import "element-theme-default/lib/button.css";

import {
  ElementButton as Button,
  SettingsEntry, SettingsEditor, SettingsGroup, SecretField,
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
  ToggleGroup,
  ToggleGroupItem,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type MarkItDownSampleSuiteResult,
  type MinerUInvocationMode,
  type MinerUSampleProgressEvent,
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
  minerUDraftMatchesSaved,
  validateMarkItDownDraft,
  validateMinerUDraft,
  type MarkItDownDraft,
  type MinerUDraft,
  type ParserEngineFieldErrors,
} from "./parser-engine-form";

const parserEngineSettingsQueryKey = ["ai", "parser-engines"] as const;

const minerUModeLabels: Record<MinerUInvocationMode, string> = {
  local: "本地 CLI",
  api: "API",
};

const minerUTierLabels: Record<MinerUTier, string> = {
  flash: "Flash · pipeline",
  basic: "Basic · pipeline",
  standard: "Standard · vlm",
  advanced: "Advanced · vlm",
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

type MinerUTestFeedback =
  | { kind: "connection"; display: TestDisplay }
  | { kind: "parsing"; display: TestDisplay; result?: MinerUSampleTestResult };

export function ParserEngineSettingsPage() {
  const queryClient = useQueryClient();
  const visible = useWorkspaceVisible();
  const settingsQuery = useQuery({
    enabled: visible,
    queryKey: parserEngineSettingsQueryKey,
    queryFn: () => commandData(commands.getParserEngineSettings()),
  });
  const [markItDownDraft, setMarkItDownDraft] = useState<MarkItDownDraft | null>(null);
  const [minerUDraft, setMinerUDraft] = useState<MinerUDraft | null>(null);
  const [markItDownErrors, setMarkItDownErrors] = useState<ParserEngineFieldErrors>({});
  const [minerUErrors, setMinerUErrors] = useState<ParserEngineFieldErrors>({});
  const [markItDownTest, setMarkItDownTest] = useState<ParserEngineTestResult | null>(null);
  const [minerUTest, setMinerUTest] = useState<MinerUTestFeedback | null>(null);
  const [sampleSuite, setSampleSuite] = useState<MarkItDownSampleSuiteResult | null>(null);
  const [saving, setBusyAction] = useState<BusyAction>(null);
  const operation = useSettingsOperation("/settings/ai/parser-engines", [
    "markitdownTest", "markitdownInstall", "markitdownSamples", "mineruTest", "mineruSample",
  ], ({ status, result, error }) => {
    if (status === "cancelled") toast.info("解析操作已取消");
    else if (error) toast.error(error.message);
    else if (result?.kind === "mineruSample") {
      const healthy = result.value.status === "healthy";
      toast[healthy ? "success" : "error"](healthy ? "MinerU 解析成功" : "MinerU 解析失败");
    } else if (result?.kind === "markitdownTest" || result?.kind === "markitdownInstall" || result?.kind === "mineruTest") {
      const name = result.kind === "mineruTest" ? "MinerU" : "MarkItDown";
      toast[result.value.status === "healthy" ? "success" : "error"](name + " " + testLabel(result.value.status));
    }
    if (result && result.kind !== "markitdownSamples") void settingsQuery.refetch();
  });
  const engine = operation.entry?.kind.startsWith("mineru") ? "minerU" : "markItDown";
  const [editor, setEditor] = useState<"markItDown" | "minerU" | null>(() =>
    operation.entry?.open ? engine : null);
  const busyAction: BusyAction = saving ?? (!operation.pending ? null :
    operation.entry?.kind === "mineruSample" ? "sample-mineru" :
    operation.entry?.kind === "mineruTest" ? "test-mineru" :
    operation.entry?.kind === "markitdownInstall" ? "install-markitdown" :
    operation.entry?.kind === "markitdownSamples" ? "samples-markitdown" : "test-markitdown");
  const minerUProgress = operation.value?.progress?.kind === "mineru" ? operation.value.progress.value : null;
  const saved = settingsQuery.data;
  const unsaved = !!saved && (editor === "markItDown"
    ? !!markItDownDraft && JSON.stringify(markItDownDraft) !== JSON.stringify(markItDownDraftFrom(saved.markItDown))
    : editor === "minerU" && !!minerUDraft && !minerUDraftMatchesSaved(minerUDraft, saved.minerU));
  useSettingsResidency("/settings/ai/parser-engines", saving ? "pending" :
    editor && (unsaved || !operation.entry?.open || editor !== engine) ? "dirty" : "clean", unsaved);

  useEffect(() => {
    const result = operation.value?.result;
    if (result?.kind === "markitdownTest" || result?.kind === "markitdownInstall") setMarkItDownTest(result.value);
    else if (result?.kind === "markitdownSamples") setSampleSuite(result.value);
    else if (result?.kind === "mineruTest") setMinerUTest({ kind: "connection", display: resultDisplay(result.value) });
    else if (result?.kind === "mineruSample") setMinerUTest({ kind: "parsing", display: resultDisplay(result.value), result: result.value });
    else if (operation.value?.error && engine === "minerU") setMinerUTest({
      kind: operation.entry?.kind === "mineruSample" ? "parsing" : "connection",
      display: failedTestDisplay(operation.value.error.message),
    });
  }, [operation.value, operation.entry?.kind, engine, editor]);

  const closeEditor = () => {
    operation.setOpen(false);
    setEditor(null);
    setMarkItDownDraft(null);
    setMinerUDraft(null);
    setMarkItDownErrors({});
    setMinerUErrors({});
    setMarkItDownTest(null);
    setMinerUTest(null);
    setSampleSuite(null);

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
      operation.setOpen(false);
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
    const config = markItDownConfigFrom(markItDownDraft);
    await operation.start(install
      ? { kind: "markitdownInstall", request: { config } }
      : { kind: "markitdownTest", request: { config } });
  };

  const runMarkItDownSamples = async () => {
    if (!markItDownDraft || busyAction) return;
    const errors = validateMarkItDownDraft(markItDownDraft);
    if (Object.keys(errors).length) {
      setMarkItDownErrors(errors);
      toast.error("请先修正 MarkItDown 配置。");
      return;
    }
    setSampleSuite(null);
    await operation.start({ kind: "markitdownSamples", request: { config: markItDownConfigFrom(markItDownDraft) } });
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
      operation.setOpen(false);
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
    setMinerUTest(null);
    await operation.start({ kind: "mineruTest", request: {
      config: minerUConfigFrom(minerUDraft), apiKeyChange: minerUApiKeyChange(minerUDraft),
    } });
  };

  const runMinerUSample = async () => {
    if (!minerUDraft || busyAction) return;
    const errors = validateMinerUDraft(minerUDraft);
    if (Object.keys(errors).length) {
      setMinerUErrors(errors);
      toast.error("请先修正 MinerU 配置。");
      return;
    }
    setMinerUTest(null);
    await operation.start({ kind: "mineruSample", request: {
      config: minerUConfigFrom(minerUDraft), apiKeyChange: minerUApiKeyChange(minerUDraft),
    } });
  };

  const isBusy = busyAction !== null;
  const cancelOperation = operation.pending && (
    <Button className="settings-action settings-action--quiet" disabled={operation.cancelling} onClick={() => void operation.cancel()}>
      {operation.cancelling ? "正在取消" : "取消操作"}
    </Button>
  );
  const markItDownDisplay = resultDisplay(
    markItDownTest,
    settingsQuery.data?.markItDown.test,
  );
  const savedMinerU = settingsQuery.data?.minerU;
  const savedMinerUDisplay = resultDisplay(null, savedMinerU?.test);
  const matchesSavedMinerU = minerUDraft && savedMinerU
    && minerUDraftMatchesSaved(minerUDraft, savedMinerU);
  const minerUDisplay = minerUTest?.display
    ?? (matchesSavedMinerU ? savedMinerUDisplay : resultDisplay(null));
  const minerUConnectionLabel = minerUDraft?.mode === "local" ? "测试命令" : "测试连接";

  return (
    <section className="ai-settings parser-engine-settings" aria-labelledby="parser-engine-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="parser-engine-heading">解析引擎</h2>
          <p>配置知识库导入文档时使用的通用解析与复杂版面解析能力。</p>
        </div>
        {!editor && operation.pending && <Button className="settings-action settings-action--quiet" onClick={() => {
          operation.setOpen(true);
          setEditor(engine);
          operation.reconnect();
        }}>查看进度</Button>}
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
              "OCR 与复杂表格 · " + minerUModeLabels[savedMinerU?.config.mode ?? minerUDraft.mode] +
              " · " +
              testLabel(savedMinerUDisplay.status)
            }
            onEdit={() => setEditor("minerU")}
            disabled={isBusy}
            actions={[
              {
                label: "测试调用",
                icon: Server,
                run: () => {
                  setEditor("minerU");
                  void testMinerU();
                },
              },
              {
                label: "测试解析",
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
              busy={!!saving || (!!operation.pending && unsaved)}
              onClose={closeEditor}
              description="使用本地命令将常规文档转为 Markdown。"
              footer={
                <div className="dialog-actions parser-engine-actions">
                  {cancelOperation}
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
              icon={<SettingsServiceIcon service="minerU" />}
              title="MinerU"
              busy={!!saving || (!!operation.pending && unsaved)}
              onClose={closeEditor}
              className="mineru-settings-editor"
              footer={
                <div className="dialog-actions">
                  {cancelOperation}
                  <Button className="settings-action settings-action--quiet" disabled={isBusy} onClick={closeEditor}>
                    取消
                  </Button>
                  <Button
                    className="settings-action settings-action--primary"
                    disabled={isBusy}
                    onClick={() => void saveMinerU()}
                  >
                    {busyAction === "save-mineru" && <LoaderCircle className="is-spinning" size={15} />}
                    保存
                  </Button>
                </div>
              }
            >
              <ToggleGroup
                type="single"
                value={minerUDraft.mode}
                aria-label="调用方式"
                className="mineru-settings-editor__mode"
                disabled={isBusy}
                onValueChange={(mode) => {
                  if (mode !== "local" && mode !== "api") return;
                  setMinerUDraft((current) => (current ? { ...current, mode } : current));
                  setMinerUErrors({});
                  setMinerUTest(null);
                }}
              >
                <ToggleGroupItem value="local">{minerUModeLabels.local}</ToggleGroupItem>
                <ToggleGroupItem value="api">{minerUModeLabels.api}</ToggleGroupItem>
              </ToggleGroup>

              <div className="mineru-settings-editor__fields">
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
                      }}
                    />
                  </Field>
                ) : (
                  <>
                    <Field
                      label="服务地址"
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
                        }}
                      />
                    </Field>
                    <Field label="API Token" error={minerUErrors.apiKey} htmlFor="mineru-api-key">
                      <SecretField
                        label="API Token"
                        saved={minerUDraft.hasSavedApiKey && !minerUDraft.apiKeyDirty ? { type: "mineru" } : undefined}
                        aria-describedby={minerUErrors.apiKey ? "mineru-api-key-error" : undefined}
                        aria-invalid={Boolean(minerUErrors.apiKey)}
                        autoComplete="new-password"
                        className="settings-field-control"
                        id="mineru-api-key"
                        placeholder="MinerU v4 API 必填"
                        value={minerUDraft.apiKey}
                        onChange={(event) => {
                          setMinerUDraft((current) =>
                            current ? { ...current, apiKey: event.target.value, apiKeyDirty: true } : current,
                          );
                          setMinerUErrors((current) => ({ ...current, apiKey: "" }));
                          setMinerUTest(null);
                        }}
                      />
                      {minerUDraft.hasSavedApiKey && minerUDraft.apiKeyDirty && !minerUDraft.apiKey && (
                        <small>保存后清除 API Token。</small>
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
                          }}
                        >
                          <Trash2 size={14} aria-hidden="true" />
                          清除 Token
                        </Button>
                      )}
                    </Field>
                  </>
                )}
                <div className="mineru-settings-editor__options">
                  <Field label="解析质量" htmlFor="mineru-tier">
                    <Select
                      disabled={isBusy}
                      value={minerUDraft.tier}
                      onValueChange={(value) => {
                        setMinerUDraft((current) =>
                          current ? { ...current, tier: value as MinerUTier } : current,
                        );
                        setMinerUTest(null);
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
                  </Field>
                  <Field label="测试超时" required error={minerUErrors.timeoutSeconds} htmlFor="mineru-timeout">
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
                        }}
                      />
                      <span>秒</span>
                    </div>
                  </Field>
                </div>
              </div>
              <section className="mineru-settings-editor__testing" aria-labelledby="mineru-test-heading">
                <div className="mineru-settings-editor__toolbar">
                  <h3 id="mineru-test-heading">测试</h3>
                  <div className="mineru-settings-editor__buttons">
                    <Button className="settings-action" disabled={isBusy} onClick={() => void testMinerU()}>
                      {busyAction === "test-mineru"
                        ? <LoaderCircle className="is-spinning" size={15} aria-hidden="true" />
                        : <Server size={15} aria-hidden="true" />}
                      {minerUConnectionLabel}
                    </Button>
                    <Button className="settings-action" disabled={isBusy} onClick={() => void runMinerUSample()}>
                      {busyAction === "sample-mineru"
                        ? <LoaderCircle className="is-spinning" size={15} aria-hidden="true" />
                        : <FileScan size={15} aria-hidden="true" />}
                      测试解析
                    </Button>
                  </div>
                </div>
                {busyAction === "test-mineru" && !minerUTest ? (
                  <p role="status">正在{minerUConnectionLabel}…</p>
                ) : minerUProgress && !minerUTest ? (
                  <MinerUProgressPanel progress={minerUProgress} />
                ) : (
                  <MinerUTestPanel
                    display={minerUDisplay}
                    kind={minerUTest?.kind}
                    sample={minerUTest?.kind === "parsing" ? minerUTest.result : undefined}
                  />
                )}
              </section>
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
  return (
    <div className={`parser-engine-test-result is-${display.status}`} role="status">
      <Icon size={17} aria-hidden="true" />
      <div>
        <strong>{testLabel(display.status)}</strong>
        {display.message && <p>{display.message}</p>}
        {display.details && <small>{display.details}</small>}
        {display.testedAt && (
          <small>{formatTestTime(display.testedAt)}{display.latencyMs !== null ? ` · ${display.latencyMs} ms` : ""}</small>
        )}
      </div>
    </div>
  );
}

function MinerUTestPanel({
  display,
  kind,
  sample,
}: {
  display: TestDisplay;
  kind?: MinerUTestFeedback["kind"] | undefined;
  sample?: MinerUSampleTestResult | undefined;
}) {
  const { status, message, details, testedAt, latencyMs } = display;
  const Icon = status === "healthy" ? CheckCircle2 : status === "failed" ? CircleX : CircleDashed;
  const title = kind === "parsing"
    ? (status === "healthy" ? "解析成功" : "解析失败")
    : testLabel(status);
  const hasDetails = details || sample?.preview || sample?.savedInputPath || sample?.savedOutputPath;
  return (
    <div className="mineru-settings-editor__result">
      <div role="status" className="mineru-settings-editor__status" data-status={status}>
        <div>
          <Icon size={15} aria-hidden="true" />
          <strong>{title}</strong>
          {testedAt && <time dateTime={testedAt}>{formatTestTime(testedAt)}</time>}
          {latencyMs !== null && <small>{latencyMs} ms</small>}
        </div>
        {status === "failed" && message && <p>{message}</p>}
      </div>
      {(hasDetails || (status === "healthy" && message && kind !== "parsing")) && (
        <details className="parser-engine-sample-preview">
          <summary>测试详情</summary>
          {status === "healthy" && kind !== "parsing" && message && <small>{message}</small>}
          {details && <small>{details}</small>}
          {sample?.preview && <pre>{sample.preview}</pre>}
          {sample?.savedInputPath && <small>测试文件 {sample.savedInputPath}</small>}
          {sample?.savedOutputPath && <small>结果文件 {sample.savedOutputPath}</small>}
        </details>
      )}
    </div>
  );
}

function MinerUProgressPanel({ progress }: { progress: MinerUSampleProgressEvent }) {
  const metricParts: string[] = [`${progress.percent}%`];
  if (progress.loadedBytes !== null && progress.totalBytes !== null) {
    metricParts.push(`${formatBytes(progress.loadedBytes)} / ${formatBytes(progress.totalBytes)}`);
  } else if (progress.loadedBytes !== null) {
    metricParts.push(formatBytes(progress.loadedBytes));
  }
  if (progress.extractedPages !== null && progress.totalPages !== null) {
    metricParts.push(`${progress.extractedPages}/${progress.totalPages} 页`);
  }
  return (
    <div className="parser-engine-progress" role="status" aria-live="polite">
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
    </div>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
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

function failedTestDisplay(message: string): TestDisplay {
  return { status: "failed", message, details: null, testedAt: null, latencyMs: null };
}

function resultDisplay(
  result: Pick<ParserEngineTestResult, keyof TestDisplay> | null,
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
