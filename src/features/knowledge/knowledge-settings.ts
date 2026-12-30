import type {
  KnowledgeMinerUModelVersion,
  KnowledgeMinerUSettings,
  KnowledgeSettings,
  KnowledgeSettingsPatch,
} from "../../lib/ipc/bindings";

export type ResolvedKnowledgeMinerUSettings = {
  modelVersion: KnowledgeMinerUModelVersion;
  batchEnabled: boolean;
  batchSize: number;
  isOcr: boolean;
  enableFormula: boolean;
  enableTable: boolean;
  language: string;
  pageRanges: string | null;
};

export const defaultKnowledgeMinerUSettings: ResolvedKnowledgeMinerUSettings = {
  modelVersion: "auto",
  batchEnabled: true,
  batchSize: 10,
  isOcr: false,
  enableFormula: true,
  enableTable: true,
  language: "ch",
  pageRanges: null,
};

export function resolveKnowledgeMinerU(
  value?: KnowledgeMinerUSettings,
): ResolvedKnowledgeMinerUSettings {
  return {
    modelVersion: value?.modelVersion ?? defaultKnowledgeMinerUSettings.modelVersion,
    batchEnabled: value?.batchEnabled ?? defaultKnowledgeMinerUSettings.batchEnabled,
    batchSize: value?.batchSize ?? defaultKnowledgeMinerUSettings.batchSize,
    isOcr: value?.isOcr ?? defaultKnowledgeMinerUSettings.isOcr,
    enableFormula: value?.enableFormula ?? defaultKnowledgeMinerUSettings.enableFormula,
    enableTable: value?.enableTable ?? defaultKnowledgeMinerUSettings.enableTable,
    language: value?.language ?? defaultKnowledgeMinerUSettings.language,
    pageRanges: value?.pageRanges ?? defaultKnowledgeMinerUSettings.pageRanges,
  };
}

export type KnowledgeSection = "general" | KnowledgeSettingsPatch["section"];
export const knowledgeSections: { id: KnowledgeSection; label: string; description: string }[] = [
  { id: "general", label: "基本信息", description: "设置知识库名称、描述与封面。" },
  { id: "models", label: "模型配置", description: "选择大语言模型和 Embedding 模型，设置向量生成的批次和并发数。" },
  { id: "storage", label: "向量存储", description: "新知识库自动使用默认向量数据库，已绑定的连接保持不变。" },
  { id: "parsing", label: "解析引擎", description: "查看各类文件使用的解析引擎，调整 PDF 与 MinerU 解析选项。" },
  { id: "chunking", label: "分块设置", description: "设置文档分块策略、父子分块及 AI 问题生成。" },
];

export const parserFileLabels: Record<string, string> = {
  doc: "Word · .doc", docx: "Word · .docx", xlsx: "Excel · .xlsx", xls: "Excel · .xls", pptx: "PowerPoint · .pptx", pdf: "普通 PDF · .pdf",
  html: "网页 · .html", htm: "网页 · .htm", txt: "纯文本 · .txt", md: "Markdown · .md",
  csv: "表格数据 · .csv", json: "JSON · .json", xml: "XML · .xml",
  code: "代码文件", jsonl: "JSON Lines · .jsonl", image: "图片", scannedPdf: "扫描 PDF", complexPdf: "复杂 PDF",
};
export function defaultParser(type: string) {
  return ["image", "pdf", "complexPdf", "scannedPdf"].includes(type) ? "mineru" : "markitdown";
}

export function embeddingDimension(dimensions: readonly number[], current: number | null) {
  return current !== null && dimensions.includes(current) ? current : dimensions[0] ?? null;
}

export const minerULanguages = [
  { value: "ch", label: "中文（ch）" },
  { value: "ch_server", label: "中文增强（ch_server）" },
  { value: "en", label: "英文（en）" },
  { value: "japan", label: "日文（japan）" },
  { value: "korean", label: "韩文（korean）" },
  { value: "chinese_cht", label: "繁体中文（chinese_cht）" },
  { value: "latin", label: "拉丁语系（latin）" },
  { value: "arabic", label: "阿拉伯语系（arabic）" },
  { value: "cyrillic", label: "西里尔语系（cyrillic）" },
  { value: "east_slavic", label: "东斯拉夫语系（east_slavic）" },
  { value: "devanagari", label: "天城文语系（devanagari）" },
  { value: "ta", label: "泰米尔语（ta）" },
  { value: "te", label: "泰卢固语（te）" },
  { value: "ka", label: "卡纳达语（ka）" },
  { value: "el", label: "希腊语（el）" },
  { value: "th", label: "泰语（th）" },
] as const;

export const knowledgeSeparators = [
  { value: "\n\n", label: "双换行（\\n\\n）" }, { value: "\n", label: "单换行（\\n）" },
  { value: "。", label: "中文句号（。）" }, { value: "！", label: "感叹号（！）" },
  { value: "?", label: "问号（?）" }, { value: "；", label: "中文分号（；）" },
  { value: ";", label: "英文分号（;）" }, { value: " ", label: "空格" },
];

export function knowledgePatch(section: KnowledgeSettingsPatch["section"], settings: KnowledgeSettings): KnowledgeSettingsPatch {
  switch (section) {
    case "models": return { section, value: settings.models };
    case "storage": return { section, value: settings.storage };
    case "parsing": return { section, value: settings.parsing };
    case "chunking": return { section, value: settings.chunking };
  }
}

export function validateKnowledgeSettings(settings: KnowledgeSettings): string | null {
  const { models, storage, parsing, chunking: c } = settings;
  const concurrency = models.embeddingConcurrency ?? 1;
  if (!Number.isInteger(concurrency) || concurrency < 1 || concurrency > 16) return "向量模型并发数必须为 1–16 的整数";
  if (!Number.isInteger(models.embeddingBatchSize) || models.embeddingBatchSize < 1 || models.embeddingBatchSize > 256) return "向量模型单次批次必须为 1–256";
  if (models.embeddingDimensions && storage.dimensions && models.embeddingDimensions !== storage.dimensions) return "Embedding 模型维度与向量存储维度不一致";
  const minerU = resolveKnowledgeMinerU(parsing.minerU);
  if (!Number.isInteger(minerU.batchSize) || minerU.batchSize < 1 || minerU.batchSize > 50) return "MinerU 单批解析文件数必须为 1–50";
  if (!minerULanguages.some((entry) => entry.value === minerU.language)) return "所选 MinerU 文档语言不受支持";
  const pageRanges = minerU.pageRanges?.trim() ?? "";
  if (pageRanges && (pageRanges.length > 64 || !/^[0-9,\-\s]+$/.test(pageRanges))) {
    return "页码范围仅支持数字、逗号和连字符（如 1-50 或 2,4-6）";
  }
  if (!Number.isInteger(c.chunkSize) || c.chunkSize < 100 || c.chunkSize > 4000 || !Number.isInteger(c.overlap) || c.overlap < 0 || c.overlap > 500 || c.overlap >= c.chunkSize) return "分块大小需为 100–4000，重叠需为 0–500 且小于分块大小";
  if (!Number.isInteger(c.parentSize) || c.parentSize < 512 || c.parentSize > 8192 || !Number.isInteger(c.childSize) || c.childSize < 64 || c.childSize > 2048 || c.parentSize <= c.childSize) return "父块需为 512–8192，子块需为 64–2048，且父块大于子块";
  if (!Number.isInteger(c.questionCount) || c.questionCount < 1 || c.questionCount > 10) return "生成问题数量必须为 1–10";
  if (c.generateQuestions && !models.llmModelId) return "启用 AI 问题生成前，请先选择 LLM";
  if (!c.separators.length) return "请至少选择一个分隔符";
  return null;
}
