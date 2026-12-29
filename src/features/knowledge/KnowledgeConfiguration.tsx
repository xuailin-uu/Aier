import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ArrowDown, ArrowUp, Save } from "lucide-react";
import { toast } from "sonner";

import { ElementButton as Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, showSaveSuccessToast } from "../../components/ui";
import { commands, type AiModel, type KnowledgeSettings, type KnowledgeSettingsPatch } from "../../lib/ipc/bindings";
import { AgentModelSelector } from "../ai-settings/chat";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { knowledgePatch, knowledgeSeparators, minerULanguages, parserFileLabels, resolveKnowledgeMinerU, validateKnowledgeSettings, type ResolvedKnowledgeMinerUSettings } from "./knowledge-settings";

type Section = KnowledgeSettingsPatch["section"];
type Option = { value: string; label: string; disabled?: boolean };

function ConfigurationSelect({ label, value, options, onChange, help }: { label: string; value: string; options: Option[]; onChange: (value: string) => void; help?: ReactNode }) {
  const missing = value !== "none" && !options.some((option) => option.value === value);
  return <div className="knowledge-field"><span>{label}</span><Select value={value} onValueChange={onChange}>
    <SelectTrigger aria-label={label}><SelectValue /></SelectTrigger><SelectContent>
      {missing && <SelectItem value={value} disabled>已失效的配置</SelectItem>}
      {options.map((option) => <SelectItem key={option.value} value={option.value} disabled={option.disabled ?? false}>{option.label}</SelectItem>)}
    </SelectContent>
  </Select>{help && <small>{help}</small>}</div>;
}

function NumericField({ label, value, min, max, onChange, help }: { label: string; value: number; min: number; max: number; onChange: (value: number) => void; help?: string }) {
  return <label className="knowledge-field"><span>{label}</span><input type="number" required step={1} min={min} max={max} value={Number.isNaN(value) ? "" : value} onChange={(event) => onChange(event.target.valueAsNumber)} />{help && <small>{help}</small>}</label>;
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
      <span>{title}</span>
      <AgentModelSelector
        title={title}
        models={allModels.filter(model => model.purpose === purpose)}
        value={value}
        clearLabel={purpose === "rerank" ? "不使用重排序模型" : "暂不选择"}
        disabled={mutation.isPending || isLoading || Boolean(loadError)}
        open={picker === purpose}
        onOpenChange={open => setPicker(open ? purpose : null)}
        onSelect={id => { select(id); setPicker(null); }}
      />
    </div>
  );
  const embedding = allModels.find((model) => model.id === draft.models.embeddingModelId);
  const update = <K extends Section>(key: K, value: KnowledgeSettings[K]) => { setError(null); setDraft((current) => ({ ...current, [key]: value })); };
  const chunks = draft.chunking;
  const chunk = <K extends keyof typeof chunks>(key: K, value: typeof chunks[K]) => update("chunking", { ...chunks, [key]: value });
  const minerU = resolveKnowledgeMinerU(draft.parsing.minerU);
  const updateMinerU = <K extends keyof ResolvedKnowledgeMinerUSettings>(key: K, value: ResolvedKnowledgeMinerUSettings[K]) => update("parsing", { ...draft.parsing, minerU: { ...minerU, [key]: value } });

  return <form className="knowledge-form knowledge-settings-form" onSubmit={(event) => {
    event.preventDefault();
    if (mutation.isPending) return;
    const invalid = validateKnowledgeSettings(draft);
    if (invalid) { setError(invalid); return; }
    mutation.mutate(knowledgePatch(section, draft));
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
        <ConfigurationSelect label="向量维度" value={draft.models.embeddingDimensions?.toString() ?? "none"} options={[{ value: "none", label: "请选择模型支持的维度" }, ...(embedding?.config.embeddingDimensions ?? []).map((value) => ({ value: String(value), label: `${value} 维` }))]} onChange={(value) => update("models", { ...draft.models, embeddingDimensions: value === "none" ? null : Number(value) })} help="维度来自模型池配置，必须与向量存储一致。更换 Embedding 模型后，已有文档需要重新索引。" />
        {modelField("rerank", "重排序模型（可选）", draft.models.rerankModelId, rerankModelId =>
          update("models", { ...draft.models, rerankModelId }))}
        <NumericField label="Embedding 单次最大批次" value={draft.models.embeddingBatchSize} min={1} max={256} onChange={(value) => update("models", { ...draft.models, embeddingBatchSize: value })} help="单次调用的文本数量上限；同时遵守模型提供方的限制。" />
        <p className="knowledge-help">没有可用模型或维度？前往<Link to="/settings/ai/models">模型池</Link>配置。</p>
      </>}
      {section === "storage" && <>
        <ConfigurationSelect label="向量存储连接" value={draft.storage.engine ?? "none"} options={[{ value: "none", label: "暂不选择" }, ...(storage.data?.configs ?? []).map((config) => ({ value: config.engine, label: `${config.name} · ${config.engine}${["healthy", "warning"].includes(config.testStatus) ? "" : "（未通过连接测试）"}`, disabled: !["healthy", "warning"].includes(config.testStatus) }))]} onChange={(value) => update("storage", { ...draft.storage, engine: value === "none" ? null : value as NonNullable<KnowledgeSettings["storage"]["engine"]>, dimensions: value === "none" ? null : draft.models.embeddingDimensions, connectionUpdatedAt: null })} help="仅可选择连接成功并已保存的数据库配置。" />
        {draft.storage.engine && <NumericField label="索引向量维度" value={draft.storage.dimensions ?? draft.models.embeddingDimensions ?? 0} min={1} max={65536} onChange={(value) => update("storage", { ...draft.storage, dimensions: value })} help="创建索引时使用此维度，必须与所选 Embedding 模型一致。" />}
        <p className="knowledge-help">连接地址、凭据与测试在<Link to="/settings/ai/vector-databases">向量数据库设置</Link>中管理。</p>
      </>}
      {section === "parsing" && <>
        <p className="knowledge-help">MarkItDown：{parsers.data?.markItDown.test.status === "healthy" ? "测试通过" : "尚未通过测试"}；MinerU：{parsers.data?.minerU.test.status === "healthy" ? "测试通过" : "尚未通过测试"}（{parsers.data?.minerU.config.mode === "api" ? "API 批量/单文件" : "本地 CLI"}）。<Link to="/settings/ai/parser-engines">配置与测试解析引擎</Link></p>
        <div className="knowledge-parser-grid">{draft.parsing.rules.map((rule, index) => {
          const minerOnly = ["image", "scannedPdf", "complexPdf"].includes(rule.fileType);
          const options = minerOnly ? [{ value: "mineru", label: "MinerU" }] : rule.fileType === "pdf" ? [{ value: "markitdown", label: "MarkItDown" }, { value: "mineru", label: "MinerU" }] : [{ value: "markitdown", label: "MarkItDown" }];
          return <ConfigurationSelect key={rule.fileType} label={parserFileLabels[rule.fileType] ?? rule.fileType} value={rule.engine} options={options} onChange={(value) => update("parsing", { ...draft.parsing, rules: draft.parsing.rules.map((entry, i) => i === index ? { ...entry, engine: value as typeof entry.engine } : entry) })} />;
        })}</div>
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
        <div className="knowledge-field"><span>分隔符（按列表顺序优先尝试）</span><div className="knowledge-separators">{chunks.separators.map((value, index) => <div className="knowledge-separator" key={value}>
          <label><input type="checkbox" checked onChange={() => chunk("separators", chunks.separators.filter((entry) => entry !== value))} />{knowledgeSeparators.find((entry) => entry.value === value)?.label}</label>
          <button type="button" className="icon-button" aria-label={`上移${knowledgeSeparators.find((entry) => entry.value === value)?.label}`} disabled={index === 0} onClick={() => { const next = [...chunks.separators]; [next[index - 1], next[index]] = [next[index]!, next[index - 1]!]; chunk("separators", next); }}><ArrowUp size={14} aria-hidden="true" /></button>
          <button type="button" className="icon-button" aria-label={`下移${knowledgeSeparators.find((entry) => entry.value === value)?.label}`} disabled={index === chunks.separators.length - 1} onClick={() => { const next = [...chunks.separators]; [next[index], next[index + 1]] = [next[index + 1]!, next[index]!]; chunk("separators", next); }}><ArrowDown size={14} aria-hidden="true" /></button>
        </div>)}{knowledgeSeparators.filter((entry) => !chunks.separators.includes(entry.value)).map((entry) => <label className="knowledge-separator" key={entry.value}><input type="checkbox" checked={false} onChange={() => chunk("separators", [...chunks.separators, entry.value])} />{entry.label}</label>)}</div></div>
        <div className="knowledge-switch-field"><div><strong>父子分块</strong><p>开启后按父块大小和重叠切分原文，在父块内按子块大小建立索引，替代普通分块大小。旧文档需重建。相邻数留空返回父块，填 0 只取命中子块。</p></div><Switch aria-label="父子分块" checked={chunks.parentChild} onCheckedChange={(value) => chunk("parentChild", value)} /></div>
        {chunks.parentChild && <div className="knowledge-settings-grid"><NumericField label="父块大小" value={chunks.parentSize} min={512} max={8192} onChange={(value) => chunk("parentSize", value)} help="默认 4096，返回给 LLM 的上下文块大小。" /><NumericField label="子块大小" value={chunks.childSize} min={64} max={2048} onChange={(value) => chunk("childSize", value)} help="默认 384，用于向量匹配，必须小于父块大小。" /></div>}
        <div className="knowledge-switch-field"><div><strong>AI 问题生成</strong><p>解析时为每个分块生成相关问题，提高检索召回率。启用后会增加解析耗时，需配置 LLM。</p></div><Switch aria-label="AI 问题生成" checked={chunks.generateQuestions} onCheckedChange={(value) => chunk("generateQuestions", value)} /></div>
        {chunks.generateQuestions && <><NumericField label="生成问题数量" value={chunks.questionCount} min={1} max={10} onChange={(value) => chunk("questionCount", value)} /><label className="knowledge-field"><span>问题生成要求</span><textarea rows={4} maxLength={2000} value={chunks.questionRequirements} placeholder="例如：生成客服用户常问的自然语言问题，避免考试题式表达。" onChange={(event) => chunk("questionRequirements", event.target.value)} /><small>指定人群、场景与表达方式；系统仍维护稳定输出格式。</small></label></>}
      </>}
    </fieldset>
    {error && <p role="alert" className="knowledge-error">{error}</p>}
    <div className="knowledge-inline-actions"><Button className="settings-action settings-action--primary" nativeType="submit" disabled={!dirty || mutation.isPending || isLoading || Boolean(loadError)}><Save size={15} aria-hidden="true" />{mutation.isPending ? "保存中…" : "保存"}</Button></div>
  </form>;
}
