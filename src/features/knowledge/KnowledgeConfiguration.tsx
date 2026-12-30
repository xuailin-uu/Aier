import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Save } from "lucide-react";
import { toast } from "sonner";

import { ElementButton as Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, showSaveSuccessToast } from "../../components/ui";
import { commands, type AiModel, type KnowledgeSettings, type KnowledgeSettingsPatch } from "../../lib/ipc/bindings";
import { AgentModelSelector } from "../ai-settings/chat";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { SeparatorOrder } from "./SeparatorOrder";
import { embeddingDimension, knowledgePatch, minerULanguages, resolveKnowledgeMinerU, validateKnowledgeSettings, type ResolvedKnowledgeMinerUSettings } from "./knowledge-settings";

type Section = KnowledgeSettingsPatch["section"];
type Option = { value: string; label: string; disabled?: boolean };

const requiredMark = <span className="knowledge-required" aria-hidden="true">*</span>;

function ConfigurationSelect({ label, value, options, onChange, help }: { label: string; value: string; options: Option[]; onChange: (value: string) => void; help?: ReactNode }) {
  const missing = value !== "none" && !options.some((option) => option.value === value);
  return <div className="knowledge-field"><span>{label} {requiredMark}</span><Select required value={value} onValueChange={onChange}>
    <SelectTrigger aria-label={label}><SelectValue /></SelectTrigger><SelectContent>
      {missing && <SelectItem value={value} disabled>已失效的配置</SelectItem>}
      {options.map((option) => <SelectItem key={option.value} value={option.value} disabled={option.disabled ?? false}>{option.label}</SelectItem>)}
    </SelectContent>
  </Select>{help && <small>{help}</small>}</div>;
}

function NumericField({ label, value, min, max, onChange, help }: { label: string; value: number; min: number; max: number; onChange: (value: number) => void; help?: string }) {
  return <label className="knowledge-field"><span>{label} {requiredMark}</span><input aria-label={label} type="number" required step={1} min={min} max={max} value={Number.isNaN(value) ? "" : value} onChange={(event) => onChange(event.target.valueAsNumber)} />{help && <small>{help}</small>}</label>;
}

export function KnowledgeConfiguration({ id, section, onDirtyChange, onPendingChange }: { id: string; section: Section; onDirtyChange: (value: boolean) => void; onPendingChange: (value: boolean) => void }) {
  const key = ["knowledge", "settings", id] as const;
  const active = useWorkspaceVisible();
  const query = useQuery({ queryKey: key, enabled: active, queryFn: () => commandData(commands.getKnowledgeBaseSettings({ knowledgeBaseId: id })), refetchOnWindowFocus: false });
  if (query.isPending) return <p role="status">正在读取配置…</p>;
  if (query.isError) return <div role="alert"><p className="knowledge-error">{knowledgeErrorMessage(query.error)}</p><Button className="settings-action" onClick={() => void query.refetch()}>重试</Button></div>;
  return <KnowledgeSettingsEditor key={`${id}:${section}`} id={id} section={section} initial={query.data} onDirtyChange={onDirtyChange} onPendingChange={onPendingChange} />;
}

function KnowledgeSettingsEditor({ id, section, initial, onDirtyChange, onPendingChange }: { id: string; section: Section; initial: KnowledgeSettings; onDirtyChange: (value: boolean) => void; onPendingChange: (value: boolean) => void }) {
  const client = useQueryClient();
  const active = useWorkspaceVisible();
  const [draft, setDraft] = useState(initial);
  const [baseline, setBaseline] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const models = useQuery({ queryKey: ["ai", "models"], queryFn: () => commandData(commands.listAiModels()), enabled: active && section === "models" });
  const storage = useQuery({ queryKey: ["ai", "vector-databases"], queryFn: () => commandData(commands.getVectorDatabaseSettings()), enabled: active && section === "storage" });
  const parsers = useQuery({ queryKey: ["ai", "parser-engines"], queryFn: () => commandData(commands.getParserEngineSettings()), enabled: active && section === "parsing" });
  const dirty = JSON.stringify(draft) !== JSON.stringify(baseline);
  const mutation = useMutation({
    mutationFn: (patch: KnowledgeSettingsPatch) => commandData(commands.saveKnowledgeBaseSettings({ knowledgeBaseId: id, patch })),
    onSuccess: (value) => { setDraft(value); setBaseline(value); setError(null); onDirtyChange(false); client.setQueryData(["knowledge", "settings", id], value); showSaveSuccessToast("知识库配置已保存"); },
    onError: (cause) => { setError(knowledgeErrorMessage(cause)); toast.error("知识库配置保存失败", { description: knowledgeErrorMessage(cause) }); },
  });
  useWorkspaceTabDraft("/ai/knowledge", dirty, "知识库配置有未保存的修改。", () => {
    setDraft(baseline);
    onDirtyChange(false);
  });
  useWorkspaceLease("/ai/knowledge", mutation.isPending, "pending");
  useEffect(() => { onDirtyChange(dirty); }, [dirty, onDirtyChange]);
  useEffect(() => {
    if (!dirty && initial !== baseline) { setDraft(initial); setBaseline(initial); }
  }, [initial, baseline, dirty]);
  useEffect(() => { onPendingChange(mutation.isPending); return () => onPendingChange(false); }, [mutation.isPending, onPendingChange]);
  const isLoading = (section === "models" && models.isPending) || (section === "storage" && storage.isPending) || (section === "parsing" && parsers.isPending);
  const loadError = section === "models" ? models.error : section === "storage" ? storage.error : section === "parsing" ? parsers.error : null;
  const allModels = models.data ?? [];
  const [picker, setPicker] = useState<AiModel["purpose"] | null>(null);
  const modelField = (purpose: AiModel["purpose"], title: string, value: string | null, select: (id: string | null) => void) => (
    <div className="knowledge-field">
      <span>{title} {(purpose === "embedding" || draft.chunking.generateQuestions) && requiredMark}</span>
      <AgentModelSelector
        title={title}
        models={allModels.filter(model => model.purpose === purpose)}
        value={value}
        clearLabel="暂不选择"
        disabled={mutation.isPending || isLoading || Boolean(loadError)}
        open={picker === purpose}
        onOpenChange={open => setPicker(open ? purpose : null)}
        onSelect={id => { select(id); setPicker(null); }}
      />
    </div>
  );
  const embedding = allModels.find((model) => model.id === draft.models.embeddingModelId);
  const dimensions = embeddingDimension(embedding?.config.embeddingDimensions ?? [], draft.models.embeddingDimensions);
  const storageEngine = draft.storage.engine ?? storage.data?.defaultEngine;
  const connection = storage.data?.configs.find(config => config.engine === storageEngine);
  const defaultStorage = storage.data?.configs.find(config => config.engine === storage.data?.defaultEngine);
  const dimensionChanged = section === "models" && !!dimensions && dimensions !== draft.models.embeddingDimensions;
  const pdf = draft.parsing.rules.find(rule => rule.fileType === "pdf");
  const update = <K extends Section>(key: K, value: KnowledgeSettings[K]) => { setError(null); setDraft((current) => ({ ...current, [key]: value })); };
  const chunks = draft.chunking;
  const chunk = <K extends keyof typeof chunks>(key: K, value: typeof chunks[K]) => update("chunking", { ...chunks, [key]: value });
  const minerU = resolveKnowledgeMinerU(draft.parsing.minerU);
  const updateMinerU = <K extends keyof ResolvedKnowledgeMinerUSettings>(key: K, value: ResolvedKnowledgeMinerUSettings[K]) => update("parsing", { ...draft.parsing, minerU: { ...minerU, [key]: value } });

  return <form className="knowledge-form knowledge-settings-form" onSubmit={(event) => {
    event.preventDefault();
    if (mutation.isPending || section === "storage") return;
    if (section === "models" && draft.models.embeddingModelId && !dimensions) {
      setError("请在模型池配置所选 Embedding 模型的向量维度。");
      return;
    }
    const settings = section === "models" ? {
      ...draft,
      models: { ...draft.models, embeddingDimensions: dimensions },
      storage: { ...draft.storage, dimensions },
    } : draft;
    const invalid = validateKnowledgeSettings(settings);
    if (invalid) { setError(invalid); return; }
    mutation.mutate(knowledgePatch(section, settings));
  }}>
    {loadError && <div role="alert" className="knowledge-error">{knowledgeErrorMessage(loadError)} <Button className="settings-action" onClick={() => { if (section === "models") void models.refetch(); if (section === "storage") void storage.refetch(); if (section === "parsing") void parsers.refetch(); }}>重试</Button></div>}
    {isLoading && <p role="status">正在读取可用配置…</p>}
    <fieldset disabled={mutation.isPending || isLoading || Boolean(loadError)}>
      {section === "models" && <>
        {modelField("chat", "LLM 大语言模型", draft.models.llmModelId, llmModelId =>
          update("models", { ...draft.models, llmModelId }))}
        {modelField("embedding", "Embedding 模型", draft.models.embeddingModelId, embeddingModelId =>
          update("models", {
            ...draft.models,
            embeddingModelId,
            embeddingDimensions: allModels.find(model => model.id === embeddingModelId)?.config.embeddingDimensions[0] ?? null,
          }))}
        <label className="knowledge-field">
          <span>向量维度</span>
          <input readOnly value={dimensions ? `${dimensions} 维` : draft.models.embeddingModelId ? "模型未配置向量维度" : "选择 Embedding 模型后自动显示"} />
          <small>向量维度来自模型池。更换模型后，已有文档需要重新索引。</small>
        </label>
        <div className="knowledge-settings-grid">
          <NumericField label="Embedding 单次最大批次" value={draft.models.embeddingBatchSize} min={1} max={256} onChange={(value) => update("models", { ...draft.models, embeddingBatchSize: value })} help="单次请求最多 16 条文本，向量维度较高时会进一步分批。" />
          <NumericField label="Embedding 并发数" value={draft.models.embeddingConcurrency ?? 1} min={1} max={16}
            onChange={embeddingConcurrency => update("models", { ...draft.models, embeddingConcurrency })}
            help="本知识库同时调用向量模型的请求数上限，范围为 1–16。" />
        </div>
        <p className="knowledge-help">向量索引需要 Embedding 模型。没有可用模型或维度？前往<Link to="/settings/ai/models">模型池</Link>配置。</p>
      </>}
      {section === "storage" && <>
        <label className="knowledge-field">
          <span>向量存储连接</span>
          <input readOnly value={connection ? `${connection.name} · ${connection.engine}${storageEngine === storage.data?.defaultEngine ? "（默认）" : ""}` : storageEngine ? "原连接已失效" : "尚未设置默认向量数据库"} />
          {connection && !["healthy", "warning"].includes(connection.testStatus) && <small role="alert">连接尚未通过测试，请前往向量数据库设置检查。</small>}
        </label>
        <label className="knowledge-field"><span>索引向量维度</span>
          <input readOnly value={draft.models.embeddingDimensions ? `${draft.models.embeddingDimensions} 维` : "请先配置 Embedding 模型"} />
        </label>
        {draft.storage.engine && defaultStorage && defaultStorage.engine !== draft.storage.engine && !!draft.models.embeddingDimensions &&
          <div className="knowledge-inline-actions">
            <Button nativeType="button" className="settings-action" disabled={mutation.isPending || !["healthy", "warning"].includes(defaultStorage.testStatus)}
              onClick={() => mutation.mutate({ section: "storage", value: { engine: defaultStorage.engine, dimensions: draft.models.embeddingDimensions, connectionUpdatedAt: null } })}>
              改用默认连接（{defaultStorage.name}）
            </Button>
            <small className="knowledge-help">切换后，已有文档需要重新索引。</small>
          </div>}
        <p className="knowledge-help">连接地址、凭据与测试在<Link to="/settings/ai/vector-databases">向量数据库设置</Link>中管理。</p>
      </>}
      {section === "parsing" && <>
        <p className="knowledge-help">MarkItDown：{parsers.data?.markItDown.test.status === "healthy" ? "测试通过" : "尚未通过测试"}；MinerU：{parsers.data?.minerU.test.status === "healthy" ? "测试通过" : "尚未通过测试"}（{parsers.data?.minerU.config.mode === "api" ? "API 批量/单文件" : "本地 CLI"}）。<Link to="/settings/ai/parser-engines">配置与测试解析引擎</Link></p>
        <div className="knowledge-parser-grid">
          {[
            ["Office 文档", "docx、doc、pptx、xlsx、xls、csv", "MarkItDown"],
            ["图片", "png、jpg、jpeg、webp", "MinerU"],
            ["其他", "代码、html、htm、json、jsonl、xml、md、txt", "MarkItDown"],
            ["PDF", "复杂 PDF、扫描 PDF", "MinerU"],
          ].map(([title, types, engine]) => <div className="knowledge-parser-rule" key={title}>
            <strong>{title}</strong><span>{engine}</span><small>{types}</small>
          </div>)}
        </div>
        {pdf && <ConfigurationSelect label="其他 PDF" value={pdf.engine}
          options={[{ value: "mineru", label: "MinerU" }, { value: "markitdown", label: "MarkItDown" }]}
          onChange={engine => update("parsing", {
            ...draft.parsing, rules: draft.parsing.rules.map(rule => rule === pdf ? { ...rule, engine: engine as typeof pdf.engine } : rule),
          })} />}
        <div className="knowledge-switch-field">
          <div>
            <strong>MinerU 批量解析（v4 API）</strong>
            <p>并发上传多份文档时自动合并为单次 /api/v4/file-urls/batch 请求。</p>
          </div>
          <Switch
            aria-label="MinerU 批量解析"
            checked={minerU.batchEnabled}
            onCheckedChange={(value) => updateMinerU("batchEnabled", value)}
          />
        </div>
        <div className="knowledge-settings-grid">
          <NumericField
            label="单批最大文件数"
            value={minerU.batchSize}
            min={1}
            max={50}
            onChange={(value) => updateMinerU("batchSize", value)}
            help="MinerU v4 单次申请上限为 50 个文件。"
          />
          <ConfigurationSelect
            label="MinerU 模型版本"
            value={minerU.modelVersion}
            options={[
              { value: "auto", label: "跟随全局解析质量" },
              { value: "pipeline", label: "pipeline（标准/快速）" },
              { value: "vlm", label: "vlm（高精度推荐）" },
              { value: "MinerU-HTML", label: "MinerU-HTML（网页）" },
            ]}
            onChange={(value) => updateMinerU("modelVersion", value as ResolvedKnowledgeMinerUSettings["modelVersion"])}
          />
          <ConfigurationSelect
            label="文档语言"
            value={minerU.language}
            options={minerULanguages.map((entry) => ({ value: entry.value, label: entry.label }))}
            onChange={(value) => updateMinerU("language", value)}
          />
          <label className="knowledge-field">
            <span>页码范围（可选）</span>
            <input
              type="text"
              maxLength={64}
              placeholder="例如：1-50 或 2,4-6"
              value={minerU.pageRanges ?? ""}
              onChange={(event) => updateMinerU("pageRanges", event.target.value.trim() ? event.target.value : null)}
            />
            <small>留空表示解析全部页面。</small>
          </label>
        </div>
        <div className="knowledge-switch-field">
          <div><strong>启用 OCR</strong><p>扫描件或图片型 PDF 建议开启。</p></div>
          <Switch aria-label="启用 OCR" checked={minerU.isOcr} onCheckedChange={(value) => updateMinerU("isOcr", value)} />
        </div>
        <div className="knowledge-switch-field">
          <div><strong>公式识别</strong><p>识别文档中的行内与块级公式。</p></div>
          <Switch aria-label="公式识别" checked={minerU.enableFormula} onCheckedChange={(value) => updateMinerU("enableFormula", value)} />
        </div>
        <div className="knowledge-switch-field">
          <div><strong>表格识别</strong><p>保留复杂表格结构输出为 Markdown。</p></div>
          <Switch aria-label="表格识别" checked={minerU.enableTable} onCheckedChange={(value) => updateMinerU("enableTable", value)} />
        </div>
      </>}
      {section === "chunking" && <>
        <ConfigurationSelect label="分块策略" value={chunks.strategy} options={[{ value: "auto", label: "自动" }, { value: "heading", label: "按标题切分" }, { value: "structure", label: "结构感知" }, { value: "length", label: "按长度切分" }]} onChange={(value) => chunk("strategy", value as typeof chunks.strategy)} help="自动根据文档结构选择策略；按标题保留章节边界；结构感知识别段落、列表与表格；按长度遵循字符上限与分隔符切分。" />
        <div className="knowledge-settings-grid"><NumericField label="分块大小（字符）" value={chunks.chunkSize} min={100} max={4000} onChange={(value) => chunk("chunkSize", value)} help="默认 512；FAQ 可用 200–400，叙述性长文档可用 1000–2000。" /><NumericField label="分块重叠（字符）" value={chunks.overlap} min={0} max={500} onChange={(value) => chunk("overlap", value)} help="默认 80；必须小于分块大小。结构化数据可用 0。" /></div>
        <div className="knowledge-field">
          <span>分隔符 {requiredMark}（拖动调整优先级）</span>
          <SeparatorOrder values={chunks.separators} disabled={mutation.isPending} onChange={values => chunk("separators", values)} />
        </div>
        <div className="knowledge-switch-field"><div><strong>父子分块</strong><p>开启后按父块大小和重叠切分原文，在父块内按子块大小建立索引，替代普通分块大小。旧文档需重建。相邻数留空返回父块，填 0 只取命中子块。</p></div><Switch aria-label="父子分块" checked={chunks.parentChild} onCheckedChange={(value) => chunk("parentChild", value)} /></div>
        {chunks.parentChild && <div className="knowledge-settings-grid"><NumericField label="父块大小" value={chunks.parentSize} min={512} max={8192} onChange={(value) => chunk("parentSize", value)} help="默认 4096，返回给 LLM 的上下文块大小。" /><NumericField label="子块大小" value={chunks.childSize} min={64} max={2048} onChange={(value) => chunk("childSize", value)} help="默认 384，用于向量匹配，必须小于父块大小。" /></div>}
        <div className="knowledge-switch-field"><div><strong>AI 问题生成</strong><p>解析时为每个分块生成相关问题，提高检索召回率。启用后会增加解析耗时，需配置 LLM。</p></div><Switch aria-label="AI 问题生成" checked={chunks.generateQuestions} onCheckedChange={(value) => chunk("generateQuestions", value)} /></div>
        {chunks.generateQuestions && <><NumericField label="生成问题数量" value={chunks.questionCount} min={1} max={10} onChange={(value) => chunk("questionCount", value)} /><label className="knowledge-field"><span>问题生成要求</span><textarea rows={4} maxLength={2000} value={chunks.questionRequirements} placeholder="例如：生成客服用户常问的自然语言问题，避免考试题式表达。" onChange={(event) => chunk("questionRequirements", event.target.value)} /><small>指定人群、场景与表达方式；系统仍维护稳定输出格式。</small></label></>}
      </>}
    </fieldset>
    {error && <p role="alert" className="knowledge-error">{error}</p>}
    {section !== "storage" && <div className="knowledge-inline-actions"><Button className="settings-action settings-action--primary" nativeType="submit" disabled={(!dirty && !dimensionChanged) || mutation.isPending || isLoading || Boolean(loadError)}><Save size={15} aria-hidden="true" />{mutation.isPending ? "保存中…" : "保存"}</Button></div>}
  </form>;
}
