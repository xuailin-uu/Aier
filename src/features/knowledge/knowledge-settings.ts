import type { KnowledgeSettings, KnowledgeSettingsPatch } from "../../lib/ipc/bindings";

export type KnowledgeSection = "general" | KnowledgeSettingsPatch["section"];
export const knowledgeSections: { id: KnowledgeSection; label: string; description: string }[] = [
  { id: "general", label: "基本信息", description: "设置知识库名称、描述与封面。" },
  { id: "models", label: "模型配置", description: "选择大语言模型、Embedding 模型及可选重排序模型。" },
  { id: "storage", label: "向量存储", description: "选择已成功测试并保存的向量存储连接。" },
  { id: "parsing", label: "解析引擎", description: "为不同类型的文件指定解析引擎。" },
  { id: "chunking", label: "分块设置", description: "设置文档分块策略、父子分块及 AI 问题生成。" },
];

export const parserFileLabels: Record<string, string> = {
  docx: "Word · .docx", pptx: "PowerPoint · .pptx", pdf: "普通 PDF · .pdf",
  html: "网页 · .html", htm: "网页 · .htm", txt: "纯文本 · .txt", md: "Markdown · .md",
  csv: "表格数据 · .csv", json: "JSON · .json", xml: "XML · .xml",
  image: "图片", scannedPdf: "扫描 PDF", complexPdf: "复杂 PDF",
};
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
  const { models, storage, chunking: c } = settings;
  if (!Number.isInteger(models.embeddingBatchSize) || models.embeddingBatchSize < 1 || models.embeddingBatchSize > 256) return "向量模型单次批次必须为 1–256";
  if (models.embeddingDimensions && storage.dimensions && models.embeddingDimensions !== storage.dimensions) return "Embedding 模型维度与向量存储维度不一致";
  if (!Number.isInteger(c.chunkSize) || c.chunkSize < 100 || c.chunkSize > 4000 || !Number.isInteger(c.overlap) || c.overlap < 0 || c.overlap > 500 || c.overlap >= c.chunkSize) return "分块大小需为 100–4000，重叠需为 0–500 且小于分块大小";
  if (!Number.isInteger(c.parentSize) || c.parentSize < 512 || c.parentSize > 8192 || !Number.isInteger(c.childSize) || c.childSize < 64 || c.childSize > 2048 || c.parentSize <= c.childSize) return "父块需为 512–8192，子块需为 64–2048，且父块大于子块";
  if (!Number.isInteger(c.questionCount) || c.questionCount < 1 || c.questionCount > 10) return "生成问题数量必须为 1–10";
  if (c.generateQuestions && !models.llmModelId) return "启用 AI 问题生成前，请先选择 LLM";
  if (!c.separators.length) return "请至少选择一个分隔符";
  return null;
}
