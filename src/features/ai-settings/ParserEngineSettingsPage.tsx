import { useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  CircleAlert,
  CircleDashed,
  CircleX,
  FileArchive,
  FileScan,
  FlaskConical,
  Image,
  LoaderCircle,
  Save,
  ScanText,
  Server,
  Trash2,
} from "lucide-react";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";
import "element-theme-default/lib/radio.css";

import {
  ElementButton as Button,
  ElementCard as Card,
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
  flash: "Flash（极速预览）",
  basic: "Basic（基础解析）",
  standard: "Standard（推荐）",
  advanced: "Advanced（高质量）",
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
  | "samples-markitdown"
  | "save-mineru"
  | "test-mineru"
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
  const [busyAction, setBusyAction] = useState<BusyAction>(null);
  const [notice, setNotice] = useState<string | null>(null);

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
      setNotice("请先修正 MarkItDown 配置。");
      return;
    }
    setBusyAction("save-markitdown");
    setNotice(null);
    try {
      const saved = await commandData(
        commands.saveMarkitdownConfig({ config: markItDownConfigFrom(markItDownDraft) }),
      );
      setMarkItDownDraft(markItDownDraftFrom(saved));
      setMarkItDownTest(null);
      updateSettings((current) => ({ ...current, markItDown: saved }));
      showSaveSuccessToast("MarkItDown 配置已保存。");
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const testMarkItDown = async () => {
    if (!markItDownDraft || busyAction) return;
    const errors = validateMarkItDownDraft(markItDownDraft);
    if (Object.keys(errors).length) {
      setMarkItDownErrors(errors);
      setNotice("请先修正 MarkItDown 配置。");
      return;
    }
    setBusyAction("test-markitdown");
    setNotice(null);
    try {
      const result = await commandData(
        commands.testMarkitdown({ config: markItDownConfigFrom(markItDownDraft) }),
      );
      setMarkItDownTest(result);
      await settingsQuery.refetch();
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const runMarkItDownSamples = async () => {
    if (!markItDownDraft || busyAction) return;
    const errors = validateMarkItDownDraft(markItDownDraft);
    if (Object.keys(errors).length) {
      setMarkItDownErrors(errors);
      setNotice("请先修正 MarkItDown 配置。");
      return;
    }
    setBusyAction("samples-markitdown");
    setNotice(null);
    setSampleSuite(null);
    try {
      const result = await commandData(
        commands.runMarkitdownSampleSuite({ config: markItDownConfigFrom(markItDownDraft) }),
      );
      setSampleSuite(result);
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const saveMinerU = async () => {
    if (!minerUDraft || busyAction) return;
    const errors = validateMinerUDraft(minerUDraft);
    if (Object.keys(errors).length) {
      setMinerUErrors(errors);
      setNotice("请先修正 MinerU 配置。");
      return;
    }
    setBusyAction("save-mineru");
    setNotice(null);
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
      showSaveSuccessToast("MinerU 配置已保存。");
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const testMinerU = async () => {
    if (!minerUDraft || busyAction) return;
    const errors = validateMinerUDraft(minerUDraft);
    if (Object.keys(errors).length) {
      setMinerUErrors(errors);
      setNotice("请先修正 MinerU 配置。");
      return;
    }
    setBusyAction("test-mineru");
    setNotice(null);
    try {
      const result = await commandData(
        commands.testMineruConnection({
          config: minerUConfigFrom(minerUDraft),
          apiKeyChange: minerUApiKeyChange(minerUDraft),
        }),
      );
      setMinerUTest(result);
      await settingsQuery.refetch();
    } catch (error) {
      setNotice(errorMessage(error));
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

  return (
    <section className="ai-settings parser-engine-settings" aria-labelledby="parser-engine-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="parser-engine-heading">解析引擎</h2>
          <p>配置知识库导入文档时使用的通用解析与复杂版面解析能力。</p>
        </div>
      </header>

      {notice && (
        <div className="settings-notice parser-engine-notice" role="alert">
          <CircleAlert size={16} aria-hidden="true" />
          <span>{notice}</span>
        </div>
      )}

      {settingsQuery.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          <span>{errorMessage(settingsQuery.error)}</span>
          <Button
            className="settings-action settings-action--test"
            disabled={settingsQuery.isFetching}
            onClick={() => void settingsQuery.refetch()}
          >
            重新加载
          </Button>
        </div>
      ) : settingsQuery.isLoading || !markItDownDraft || !minerUDraft ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />正在读取解析引擎配置…
        </div>
      ) : (
        <div className="parser-engine-settings__content">
          <Card
            className="parser-engine-routing-card"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={(
              <CardHeading
                icon={FileScan}
                title="知识库解析路由"
                description="按文档特征选择解析引擎；复杂 PDF 可在知识库导入时切换为 MinerU。"
              />
            )}
          >
            <div className="parser-engine-routing-grid">
              <div className="parser-engine-route">
                <span className="parser-engine-route__icon" aria-hidden="true">
                  <ScanText size={18} />
                </span>
                <div>
                  <strong>MarkItDown · 通用解析</strong>
                  <p>保留标题、列表、表格和链接等结构，输出适合检索与分块的 Markdown。</p>
                  <div className="parser-engine-format-list" aria-label="MarkItDown 支持格式">
                    {markItDownFormats.map((format) => <span key={format}>{format}</span>)}
                  </div>
                </div>
              </div>
              <div className="parser-engine-route">
                <span className="parser-engine-route__icon" aria-hidden="true">
                  <Image size={18} />
                </span>
                <div>
                  <strong>MinerU · 视觉与复杂版面</strong>
                  <p>用于图片、扫描件、多栏排版、公式、复杂表格及需要 OCR 的 PDF。</p>
                  <div className="parser-engine-format-list" aria-label="MinerU 适用场景">
                    <span>图片 / 扫描件</span><span>复杂 PDF</span><span>公式与复杂表格</span>
                  </div>
                </div>
              </div>
            </div>
          </Card>

          <Card
            className="parser-engine-config-card"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={(
              <CardHeading
                icon={ScanText}
                title="MarkItDown"
                description="Microsoft MarkItDown 本地命令，用于常规知识库文档解析。"
              />
            )}
          >
            <div className="parser-engine-field-grid">
              <Field
                label="可执行文件"
                required
                error={markItDownErrors.executablePath}
                htmlFor="markitdown-executable"
              >
                <input
                  aria-describedby={markItDownErrors.executablePath ? "markitdown-executable-error" : undefined}
                  aria-invalid={Boolean(markItDownErrors.executablePath)}
                  className="settings-field-control"
                  id="markitdown-executable"
                  placeholder="markitdown 或完整路径"
                  spellCheck={false}
                  value={markItDownDraft.executablePath}
                  onChange={(event) => {
                    setMarkItDownDraft((current) => current ? { ...current, executablePath: event.target.value } : current);
                    setMarkItDownErrors((current) => ({ ...current, executablePath: "" }));
                    setMarkItDownTest(null);
                    setSampleSuite(null);
                  }}
                />
                <small>仅允许 markitdown / markitdown.exe；应用会自动查找 PATH、uv 与 Python 用户脚本目录。</small>
              </Field>
              <Field
                label="单文件超时"
                required
                error={markItDownErrors.timeoutSeconds}
                htmlFor="markitdown-timeout"
              >
                <div className="parser-engine-input-suffix">
                  <input
                    aria-describedby={markItDownErrors.timeoutSeconds ? "markitdown-timeout-error" : undefined}
                    aria-invalid={Boolean(markItDownErrors.timeoutSeconds)}
                    className="settings-field-control"
                    id="markitdown-timeout"
                    inputMode="numeric"
                    min={5}
                    max={120}
                    type="number"
                    value={markItDownDraft.timeoutSeconds}
                    onChange={(event) => {
                      setMarkItDownDraft((current) => current ? { ...current, timeoutSeconds: event.target.value } : current);
                      setMarkItDownErrors((current) => ({ ...current, timeoutSeconds: "" }));
                      setMarkItDownTest(null);
                    }}
                  />
                  <span>秒</span>
                </div>
              </Field>
            </div>
            <EngineTestPanel display={markItDownDisplay} />
            <div className="parser-engine-actions">
              <Button
                className="settings-action settings-action--test"
                disabled={isBusy}
                onClick={() => void runMarkItDownSamples()}
              >
                {busyAction === "samples-markitdown" ? <LoaderCircle className="is-spinning" size={15} /> : <FlaskConical size={15} aria-hidden="true" />}
                生成并解析测试文件
              </Button>
              <span className="parser-engine-actions__spacer" />
              <Button
                className="settings-action settings-action--test"
                disabled={isBusy}
                onClick={() => void testMarkItDown()}
              >
                {busyAction === "test-markitdown" ? <LoaderCircle className="is-spinning" size={15} /> : <FileScan size={15} aria-hidden="true" />}
                测试解析
              </Button>
              <Button
                className="settings-action settings-action--primary"
                disabled={isBusy}
                onClick={() => void saveMarkItDown()}
              >
                {busyAction === "save-markitdown" ? <LoaderCircle className="is-spinning" size={15} /> : <Save size={15} aria-hidden="true" />}
                保存
              </Button>
            </div>
            {sampleSuite && <SampleSuitePanel suite={sampleSuite} />}
          </Card>

          <Card
            className="parser-engine-config-card"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={(
              <CardHeading
                icon={Server}
                title="MinerU"
                description="支持调用本机 MinerU CLI，或连接自托管及云端 V1 API。"
              />
            )}
          >
            <div className="parser-engine-mode-group" role="radiogroup" aria-label="MinerU 调用方式">
              {(Object.keys(minerUModeLabels) as MinerUInvocationMode[]).map((mode) => (
                <Radio
                  checked={minerUDraft.mode === mode}
                  className={minerUDraft.mode === mode ? "parser-engine-mode-option is-active" : "parser-engine-mode-option"}
                  disabled={isBusy}
                  key={mode}
                  value={mode}
                  onChange={() => {
                    setMinerUDraft((current) => current ? { ...current, mode } : current);
                    setMinerUErrors({});
                    setMinerUTest(null);
                  }}
                >
                  <strong>{minerUModeLabels[mode]}</strong>
                  <span>{mode === "local" ? "直接调用当前计算机上的 mineru 命令" : "通过服务根地址调用 /v1/* 接口"}</span>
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
                      setMinerUDraft((current) => current ? { ...current, executablePath: event.target.value } : current);
                      setMinerUErrors((current) => ({ ...current, executablePath: "" }));
                      setMinerUTest(null);
                    }}
                  />
                  <small>支持 mineru 与 mineru-kit；连接测试验证命令入口，模型状态在首次真实解析时确认。</small>
                </Field>
              ) : (
                <>
                  <Field
                    label="API 服务根地址"
                    required
                    error={minerUErrors.apiBaseUrl}
                    htmlFor="mineru-api-url"
                  >
                    <input
                      aria-describedby={minerUErrors.apiBaseUrl ? "mineru-api-url-error" : undefined}
                      aria-invalid={Boolean(minerUErrors.apiBaseUrl)}
                      className="settings-field-control"
                      id="mineru-api-url"
                      placeholder="http://127.0.0.1:8000"
                      spellCheck={false}
                      type="url"
                      value={minerUDraft.apiBaseUrl}
                      onChange={(event) => {
                        setMinerUDraft((current) => current ? { ...current, apiBaseUrl: event.target.value } : current);
                        setMinerUErrors((current) => ({ ...current, apiBaseUrl: "" }));
                        setMinerUTest(null);
                      }}
                    />
                    <small>填写 /v1 之前的地址；测试使用 GET /v1/health。</small>
                  </Field>
                  <Field
                    label="API Key"
                    error={minerUErrors.apiKey}
                    htmlFor="mineru-api-key"
                  >
                    <input
                      aria-describedby={minerUErrors.apiKey ? "mineru-api-key-error" : undefined}
                      aria-invalid={Boolean(minerUErrors.apiKey)}
                      autoComplete="new-password"
                      className="settings-field-control"
                      id="mineru-api-key"
                      placeholder={minerUDraft.hasSavedApiKey && !minerUDraft.apiKeyDirty ? "已安全保存，留空不修改" : "本地匿名服务可留空"}
                      type="password"
                      value={minerUDraft.apiKey}
                      onChange={(event) => {
                        setMinerUDraft((current) => current ? { ...current, apiKey: event.target.value, apiKeyDirty: true } : current);
                        setMinerUErrors((current) => ({ ...current, apiKey: "" }));
                        setMinerUTest(null);
                      }}
                    />
                    {minerUDraft.hasSavedApiKey && !minerUDraft.apiKeyDirty && <small>API Key 已通过 Windows DPAPI 保护。</small>}
                    {minerUDraft.hasSavedApiKey && minerUDraft.apiKeyDirty && !minerUDraft.apiKey && (
                      <small>保存后将清除已保护的 API Key。</small>
                    )}
                    {minerUDraft.hasSavedApiKey && !minerUDraft.apiKeyDirty && (
                      <Button
                        className="settings-action settings-action--delete parser-engine-clear-secret"
                        disabled={isBusy}
                        size="small"
                        onClick={() => {
                          setMinerUDraft((current) => current ? { ...current, apiKey: "", apiKeyDirty: true } : current);
                          setMinerUTest(null);
                        }}
                      >
                        <Trash2 size={14} aria-hidden="true" />清除已保存 Key
                      </Button>
                    )}
                  </Field>
                </>
              )}
              <Field label="解析质量" htmlFor="mineru-tier">
                <Select
                  value={minerUDraft.tier}
                  onValueChange={(value) => {
                    setMinerUDraft((current) => current ? { ...current, tier: value as MinerUTier } : current);
                    setMinerUTest(null);
                  }}
                >
                  <SelectTrigger id="mineru-tier" aria-label="MinerU 解析质量"><SelectValue /></SelectTrigger>
                  <SelectContent>
                    {(Object.keys(minerUTierLabels) as MinerUTier[]).map((tier) => (
                      <SelectItem value={tier} key={tier}>{minerUTierLabels[tier]}</SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <small>Flash 最快，Basic 资源占用较低，Standard 适合复杂 PDF，Advanced 质量优先。</small>
              </Field>
              <Field
                label="连接超时"
                required
                error={minerUErrors.timeoutSeconds}
                htmlFor="mineru-timeout"
              >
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
                      setMinerUDraft((current) => current ? { ...current, timeoutSeconds: event.target.value } : current);
                      setMinerUErrors((current) => ({ ...current, timeoutSeconds: "" }));
                      setMinerUTest(null);
                    }}
                  />
                  <span>秒</span>
                </div>
              </Field>
            </div>
            <EngineTestPanel display={minerUDisplay} />
            <div className="parser-engine-actions">
              <span className="parser-engine-actions__spacer" />
              <Button
                className="settings-action settings-action--test"
                disabled={isBusy}
                onClick={() => void testMinerU()}
              >
                {busyAction === "test-mineru" ? <LoaderCircle className="is-spinning" size={15} /> : <FileScan size={15} aria-hidden="true" />}
                {minerUDraft.mode === "api" ? "测试连接" : "测试本地命令"}
              </Button>
              <Button
                className="settings-action settings-action--primary"
                disabled={isBusy}
                onClick={() => void saveMinerU()}
              >
                {busyAction === "save-mineru" ? <LoaderCircle className="is-spinning" size={15} /> : <Save size={15} aria-hidden="true" />}
                保存
              </Button>
            </div>
          </Card>
        </div>
      )}
    </section>
  );
}

function CardHeading({
  icon: Icon,
  title,
  description,
}: {
  icon: typeof FileArchive;
  title: string;
  description: string;
}) {
  return (
    <div className="parser-engine-card-heading">
      <span aria-hidden="true"><Icon size={18} /></span>
      <div><h3>{title}</h3><p>{description}</p></div>
    </div>
  );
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
